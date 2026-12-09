// Package controller exposes the session manager over a user-owned Unix socket.
package controller

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"path/filepath"
	"sync"
	"syscall"
	"time"

	"github.com/narasaka/kamui/internal/askpass"
	"github.com/narasaka/kamui/internal/browser"
	"github.com/narasaka/kamui/internal/mirror"
	"github.com/narasaka/kamui/internal/proxy"
	"github.com/narasaka/kamui/internal/session"
	"github.com/narasaka/kamui/internal/ssh"
	"github.com/narasaka/kamui/internal/state"
	"github.com/narasaka/kamui/internal/version"
)

const maximumMessageSize = 1 << 20

// ProtocolVersion changes when the controller wire contract is incompatible.
const ProtocolVersion = 5

// Identity is the authenticated protocol/build identity of one controller.
type Identity struct {
	Protocol int    `json:"protocol"`
	Build    string `json:"build"`
	PID      int    `json:"pid,omitempty"`
	Legacy   bool   `json:"-"`
}

// Client sends lifecycle commands to a running controller.
type Client struct {
	Layout      state.Layout
	Diagnostics io.Writer
	// Prompter answers OpenSSH prompts for an interactive connection. When it
	// is nil, the controller does not relay prompts.
	Prompter askpass.Prompter
}

// Identity authenticates the resident controller and reports its protocol and
// build before a lifecycle command is sent. A v0.0.4 response has no identity
// payload and is reported as Legacy.
func (c Client) Identity(ctx context.Context) (Identity, error) {
	token, err := os.ReadFile(c.Layout.Token)
	if err != nil {
		return Identity{}, fmt.Errorf("read controller token: %w", err)
	}
	connection, err := (&net.Dialer{}).DialContext(ctx, "unix", c.Layout.Socket)
	if err != nil {
		return Identity{}, fmt.Errorf("contact Kamui controller: %w", err)
	}
	defer func() { _ = connection.Close() }()
	peerPID, _ := peerProcessID(connection)
	request := wireRequest{Token: string(token), Operation: session.Status, Probe: true}
	if err := json.NewEncoder(connection).Encode(request); err != nil {
		return Identity{}, fmt.Errorf("send controller identity request: %w", err)
	}
	var response wireResponse
	if err := json.NewDecoder(io.LimitReader(connection, maximumMessageSize)).Decode(&response); err != nil {
		return Identity{}, fmt.Errorf("read controller identity response: %w", err)
	}
	if response.Error != "" {
		return Identity{}, errors.New(response.Error)
	}
	if response.Identity == nil {
		return Identity{Legacy: true, PID: peerPID}, nil
	}
	identity := *response.Identity
	if identity.PID == 0 {
		identity.PID = peerPID
	}
	return identity, nil
}

// Shutdown gracefully stops the exact authenticated controller identity that
// the caller previously negotiated.
func (c Client) Shutdown(ctx context.Context, expected Identity) error {
	token, err := os.ReadFile(c.Layout.Token)
	if err != nil {
		return fmt.Errorf("read controller token: %w", err)
	}
	connection, err := (&net.Dialer{}).DialContext(ctx, "unix", c.Layout.Socket)
	if err != nil {
		return fmt.Errorf("contact Kamui controller: %w", err)
	}
	defer func() { _ = connection.Close() }()
	request := wireRequest{
		Token: string(token), Shutdown: true,
		ExpectedProtocol: expected.Protocol, ExpectedBuild: expected.Build,
	}
	if err := json.NewEncoder(connection).Encode(request); err != nil {
		return fmt.Errorf("send controller shutdown request: %w", err)
	}
	var response wireResponse
	if err := json.NewDecoder(io.LimitReader(connection, maximumMessageSize)).Decode(&response); err != nil {
		return fmt.Errorf("read controller shutdown response: %w", err)
	}
	if response.Error != "" {
		return errors.New(response.Error)
	}
	return nil
}

// ShutdownLegacy migrates a v0.0.4 controller, which predates the authenticated
// shutdown request. It signals only the kernel-reported PID on a freshly
// authenticated control connection; filesystem PID metadata is never trusted.
func (c Client) ShutdownLegacy(ctx context.Context, expected Identity) error {
	if !expected.Legacy || expected.PID <= 0 {
		return fmt.Errorf("legacy controller has no verified peer PID")
	}
	current, err := c.Identity(ctx)
	if err != nil {
		return err
	}
	if !current.Legacy || current.PID != expected.PID {
		return fmt.Errorf("controller identity changed before legacy shutdown")
	}
	process, err := os.FindProcess(current.PID)
	if err != nil {
		return fmt.Errorf("find verified legacy controller: %w", err)
	}
	if err := process.Signal(syscall.SIGTERM); err != nil {
		return fmt.Errorf("terminate verified legacy controller: %w", err)
	}
	return nil
}

// Execute performs one command through the controller socket.
func (c Client) Execute(ctx context.Context, command session.Command) (session.Result, error) {
	return c.execute(ctx, command, false)
}

// ExecuteAsync asks the controller to accept a command without waiting for its
// lifecycle work to finish.
func (c Client) ExecuteAsync(ctx context.Context, command session.Command) error {
	_, err := c.execute(ctx, command, true)
	return err
}

func (c Client) execute(ctx context.Context, command session.Command, async bool) (session.Result, error) {
	token, err := os.ReadFile(c.Layout.Token)
	if err != nil {
		return session.Result{}, fmt.Errorf("read controller token: %w", err)
	}
	connection, err := (&net.Dialer{}).DialContext(ctx, "unix", c.Layout.Socket)
	if err != nil {
		return session.Result{}, fmt.Errorf("contact Kamui controller: %w", err)
	}
	defer func() { _ = connection.Close() }()
	request := wireRequest{
		Token:             string(token),
		Operation:         command.Operation,
		Destination:       command.Destination.String(),
		Browser:           command.Browser,
		URLs:              command.URLs,
		Async:             async,
		SkipBrowser:       command.SkipBrowser,
		IdleTimeout:       command.IdleTimeout,
		StopBrowserOnStop: command.StopBrowserOnStop,
		LoopbackMode:      command.LoopbackMode,
		Unattended:        command.Unattended,
		NoPrompts:         command.NoPrompts,
		EnableMirror:      command.EnableMirror,
		Prompts:           c.Prompter != nil && !async && !command.Unattended && !command.NoPrompts,
	}
	if command.PortPolicy != nil {
		request.PortPolicy = &wirePortPolicy{ExcludedRanges: command.PortPolicy.ExcludedRanges()}
	}
	request.StopPorts = command.StopPorts
	encoder := json.NewEncoder(connection)
	if err := encoder.Encode(request); err != nil {
		return session.Result{}, fmt.Errorf("send controller command: %w", err)
	}
	finished := make(chan struct{})
	defer close(finished)
	responses := readResponses(connection, finished)
	var prompt *pendingPrompt
	defer func() { prompt.cancel() }()
	// answerErr records a failed answer write; the controller may already
	// have sent the attempt's result, which is the more useful error.
	var answerErr error
	for {
		var response wireResponse
		select {
		case received := <-responses:
			if received.err != nil {
				if answerErr != nil {
					return session.Result{}, answerErr
				}
				return session.Result{}, fmt.Errorf("read controller response: %w", received.err)
			}
			response = received.response
		case answered := <-prompt.answers():
			prompt = nil
			answer := wireAnswer{OK: true, Answer: answered.text}
			switch {
			case errors.Is(answered.err, askpass.ErrDeclined):
				answer = wireAnswer{}
			case answered.err != nil:
				return session.Result{}, answered.err
			}
			if err := encoder.Encode(answer); err != nil {
				answerErr = fmt.Errorf("send OpenSSH prompt answer: %w", err)
			}
			continue
		}
		if response.Prompt != nil {
			if !request.Prompts || prompt != nil {
				return session.Result{}, errors.New("controller sent an unexpected OpenSSH prompt")
			}
			prompt = startPrompt(ctx, c.Prompter, *response.Prompt)
			continue
		}
		if response.Diagnostic != "" {
			if c.Diagnostics != nil {
				if _, err := io.WriteString(c.Diagnostics, response.Diagnostic); err != nil {
					return session.Result{}, fmt.Errorf("write controller diagnostic: %w", err)
				}
			}
			continue
		}
		if response.Error != "" {
			return session.Result{}, errors.New(response.Error)
		}
		return response.Result.sessionResult()
	}
}

type decodedResponse struct {
	response wireResponse
	err      error
}

// readResponses decodes controller messages until the connection fails or
// the caller finishes, so the client notices the final result while a prompt
// is open.
func readResponses(connection net.Conn, finished <-chan struct{}) <-chan decodedResponse {
	responses := make(chan decodedResponse)
	go func() {
		decoder := json.NewDecoder(io.LimitReader(connection, maximumMessageSize))
		for {
			var response wireResponse
			err := decoder.Decode(&response)
			select {
			case responses <- decodedResponse{response: response, err: err}:
			case <-finished:
				return
			}
			if err != nil {
				return
			}
		}
	}()
	return responses
}

type promptAnswer struct {
	text string
	err  error
}

// pendingPrompt is one prompt being answered by the requester's Prompter.
type pendingPrompt struct {
	stop   context.CancelFunc
	answer chan promptAnswer
}

func startPrompt(ctx context.Context, prompter askpass.Prompter, prompt askpass.Prompt) *pendingPrompt {
	promptContext, stop := context.WithCancel(ctx)
	pending := &pendingPrompt{stop: stop, answer: make(chan promptAnswer, 1)}
	go func() {
		text, err := prompter(promptContext, prompt)
		pending.answer <- promptAnswer{text: text, err: err}
	}()
	return pending
}

// answers is nil, and so never ready, when no prompt is open.
func (p *pendingPrompt) answers() <-chan promptAnswer {
	if p == nil {
		return nil
	}
	return p.answer
}

// cancel abandons an open prompt and waits for the Prompter to restore the
// terminal before the command reports its result.
func (p *pendingPrompt) cancel() {
	if p == nil {
		return
	}
	p.stop()
	<-p.answer
}

// Server is one controller listener holding the advisory controller lock.
type Server struct {
	layout     state.Layout
	listener   net.Listener
	lock       *os.File
	token      string
	manager    *session.Manager
	ctx        context.Context
	cancel     context.CancelFunc
	closeOnce  sync.Once
	closeError error
	handlers   sync.WaitGroup
	done       chan struct{}
	stopped    chan struct{}
	identity   Identity
}

// Start acquires the controller lock and begins accepting requests.
func Start(ctx context.Context, layout state.Layout, manager *session.Manager) (*Server, error) {
	return StartWithIdentity(ctx, layout, manager, Identity{
		Protocol: ProtocolVersion,
		Build:    version.BuildIdentity(),
		PID:      os.Getpid(),
	})
}

// StartWithIdentity starts a controller with an explicit identity. Production
// uses Start; the explicit form makes upgrade negotiation testable.
func StartWithIdentity(ctx context.Context, layout state.Layout, manager *session.Manager, identity Identity) (*Server, error) {
	if err := layout.Ensure(); err != nil {
		return nil, err
	}
	lock, err := os.OpenFile(layout.Lock, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, fmt.Errorf("open controller lock: %w", err)
	}
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		_ = lock.Close()
		return nil, fmt.Errorf("another Kamui controller owns %s: %w", layout.Lock, err)
	}
	if err := os.Remove(layout.Socket); err != nil && !os.IsNotExist(err) {
		_ = syscall.Flock(int(lock.Fd()), syscall.LOCK_UN)
		_ = lock.Close()
		return nil, fmt.Errorf("remove stale controller socket: %w", err)
	}
	listener, err := net.Listen("unix", layout.Socket)
	if err != nil {
		_ = syscall.Flock(int(lock.Fd()), syscall.LOCK_UN)
		_ = lock.Close()
		return nil, fmt.Errorf("listen on controller socket: %w", err)
	}
	if err := os.Chmod(layout.Socket, 0o600); err != nil {
		_ = listener.Close()
		_ = syscall.Flock(int(lock.Fd()), syscall.LOCK_UN)
		_ = lock.Close()
		return nil, fmt.Errorf("protect controller socket: %w", err)
	}
	token, err := writeToken(layout.Token)
	if err != nil {
		_ = listener.Close()
		_ = syscall.Flock(int(lock.Fd()), syscall.LOCK_UN)
		_ = lock.Close()
		return nil, err
	}
	serverContext, cancel := context.WithCancel(ctx)
	server := &Server{
		layout: layout, listener: listener, lock: lock, token: token,
		manager: manager, ctx: serverContext, cancel: cancel, done: make(chan struct{}), stopped: make(chan struct{}), identity: identity,
	}
	go server.accept()
	go func() {
		<-serverContext.Done()
		_ = server.Close()
	}()
	return server, nil
}

func (s *Server) accept() {
	defer close(s.done)
	for {
		connection, err := s.listener.Accept()
		if err != nil {
			return
		}
		s.handlers.Add(1)
		go func() {
			defer s.handlers.Done()
			defer func() { _ = connection.Close() }()
			s.handle(connection)
		}()
	}
}

func (s *Server) handle(connection net.Conn) {
	responses := &responseWriter{encoder: json.NewEncoder(connection)}
	decoder := json.NewDecoder(io.LimitReader(connection, maximumMessageSize))
	var request wireRequest
	if err := decoder.Decode(&request); err != nil {
		_ = responses.Encode(wireResponse{Error: "malformed controller request"})
		return
	}
	if subtle.ConstantTimeCompare([]byte(request.Token), []byte(s.token)) != 1 {
		_ = responses.Encode(wireResponse{Error: "controller authentication failed"})
		return
	}
	if request.Probe {
		_ = responses.Encode(wireResponse{Identity: &s.identity})
		return
	}
	if request.Shutdown {
		if request.ExpectedProtocol != s.identity.Protocol || request.ExpectedBuild != s.identity.Build {
			_ = responses.Encode(wireResponse{Error: "controller identity changed before shutdown"})
			return
		}
		_ = responses.Encode(wireResponse{})
		go func() { _ = s.Close() }()
		return
	}
	var destination session.Destination
	var err error
	if request.Destination != "" {
		destination, err = session.ParseDestination(request.Destination)
		if err != nil {
			_ = responses.Encode(wireResponse{Error: err.Error()})
			return
		}
	} else if request.Operation != session.Status && request.Operation != session.StopAll {
		_ = responses.Encode(wireResponse{Error: "SSH destination is required"})
		return
	}
	command := session.Command{
		Operation: request.Operation, Destination: destination, Browser: request.Browser, URLs: request.URLs,
		SkipBrowser:       request.SkipBrowser,
		IdleTimeout:       request.IdleTimeout,
		StopBrowserOnStop: request.StopBrowserOnStop,
		LoopbackMode:      request.LoopbackMode,
		Unattended:        request.Unattended,
		NoPrompts:         request.NoPrompts,
		EnableMirror:      request.EnableMirror,
		StopPorts:         request.StopPorts,
		Diagnostics:       responses,
	}
	if request.PortPolicy != nil {
		policy := mirror.NewPortPolicy(request.PortPolicy.ExcludedRanges)
		command.PortPolicy = &policy
	}
	if request.Async {
		command.Diagnostics = nil
		_ = responses.Encode(wireResponse{})
		// Close waits for handlers, including this background request.
		s.handlers.Add(1)
		go func() {
			defer s.handlers.Done()
			_, _ = s.manager.Execute(s.ctx, command)
		}()
		return
	}
	if request.Prompts && request.Operation == session.Ensure && !request.Unattended && !request.NoPrompts {
		broker, err := askpass.NewBroker(s.ctx, s.layout.Runtime, relayPrompts(responses, decoder))
		if err != nil {
			// Connections that need no prompt still work without the relay.
			_, _ = fmt.Fprintf(responses, "NOTICE: OpenSSH prompts cannot be relayed to this terminal: %v\n", err)
		} else {
			defer func() { _ = broker.Close() }()
			command.Askpass = &ssh.Askpass{Socket: broker.Socket(), Token: broker.Token(), Waiting: broker.Waiting}
		}
	}
	result, err := s.manager.Execute(s.ctx, command)
	if err != nil {
		_ = responses.Encode(wireResponse{Error: err.Error()})
		return
	}
	_ = responses.Encode(wireResponse{Result: makeWireResult(result)})
}

// relayPrompts sends each OpenSSH prompt to the requesting client and waits
// for its answer on the same connection. The broker serializes calls.
func relayPrompts(responses *responseWriter, decoder *json.Decoder) askpass.Prompter {
	return func(ctx context.Context, prompt askpass.Prompt) (string, error) {
		// Cancellation is permanent for a broker. Checking first ensures that
		// an abandoned answer read never overlaps a new one.
		if err := ctx.Err(); err != nil {
			return "", err
		}
		if err := responses.Encode(wireResponse{Prompt: &prompt}); err != nil {
			return "", err
		}
		type reply struct {
			answer wireAnswer
			err    error
		}
		replies := make(chan reply, 1)
		go func() {
			var answer wireAnswer
			err := decoder.Decode(&answer)
			replies <- reply{answer: answer, err: err}
		}()
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case received := <-replies:
			if received.err != nil {
				return "", received.err
			}
			if !received.answer.OK {
				return "", askpass.ErrDeclined
			}
			return received.answer.Answer, nil
		}
	}
}

type responseWriter struct {
	mu      sync.Mutex
	encoder *json.Encoder
}

func (w *responseWriter) Encode(response wireResponse) error {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.encoder.Encode(response)
}

func (w *responseWriter) Write(value []byte) (int, error) {
	if len(value) == 0 {
		return 0, nil
	}
	if err := w.Encode(wireResponse{Diagnostic: string(value)}); err != nil {
		return 0, err
	}
	return len(value), nil
}

// Close stops the listener and releases the controller lock.
func (s *Server) Close() error {
	s.closeOnce.Do(func() {
		s.cancel()
		s.closeError = s.listener.Close()
		<-s.done
		s.handlers.Wait()
		s.closeError = errors.Join(s.closeError, s.manager.Close())
		if err := os.Remove(s.layout.Socket); err != nil && !os.IsNotExist(err) {
			s.closeError = errors.Join(s.closeError, err)
		}
		if err := os.Remove(s.layout.Token); err != nil && !os.IsNotExist(err) {
			s.closeError = errors.Join(s.closeError, err)
		}
		s.closeError = errors.Join(s.closeError, syscall.Flock(int(s.lock.Fd()), syscall.LOCK_UN), s.lock.Close())
		close(s.stopped)
	})
	if errors.Is(s.closeError, net.ErrClosed) {
		return nil
	}
	return s.closeError
}

// Done closes after the controller listener has stopped.
func (s *Server) Done() <-chan struct{} { return s.stopped }

func writeToken(path string) (string, error) {
	bytes := make([]byte, 32)
	if _, err := rand.Read(bytes); err != nil {
		return "", fmt.Errorf("generate controller token: %w", err)
	}
	token := hex.EncodeToString(bytes)
	temporary, err := os.CreateTemp(filepath.Dir(path), "controller-token-*")
	if err != nil {
		return "", fmt.Errorf("create controller token: %w", err)
	}
	temporaryPath := temporary.Name()
	defer func() { _ = os.Remove(temporaryPath) }()
	if err := temporary.Chmod(0o600); err != nil {
		_ = temporary.Close()
		return "", err
	}
	if _, err := temporary.WriteString(token); err != nil {
		_ = temporary.Close()
		return "", err
	}
	if err := temporary.Close(); err != nil {
		return "", err
	}
	if err := os.Rename(temporaryPath, path); err != nil {
		return "", fmt.Errorf("install controller token: %w", err)
	}
	return token, nil
}

type wireRequest struct {
	Token             string             `json:"token"`
	Operation         session.Operation  `json:"operation"`
	Destination       string             `json:"destination"`
	Browser           browser.Selection  `json:"browser"`
	URLs              []string           `json:"urls,omitempty"`
	Async             bool               `json:"async,omitempty"`
	SkipBrowser       bool               `json:"skipBrowser,omitempty"`
	IdleTimeout       time.Duration      `json:"idleTimeout,omitempty"`
	StopBrowserOnStop bool               `json:"stopBrowserOnStop,omitempty"`
	LoopbackMode      proxy.LoopbackMode `json:"loopbackMode,omitempty"`
	Unattended        bool               `json:"unattended,omitempty"`
	NoPrompts         bool               `json:"noPrompts,omitempty"`
	EnableMirror      bool               `json:"enableMirror,omitempty"`
	Prompts           bool               `json:"prompts,omitempty"`
	PortPolicy        *wirePortPolicy    `json:"portPolicy,omitempty"`
	StopPorts         []mirror.PortRange `json:"stopPorts,omitempty"`
	Probe             bool               `json:"probe,omitempty"`
	Shutdown          bool               `json:"shutdown,omitempty"`
	ExpectedProtocol  int                `json:"expectedProtocol,omitempty"`
	ExpectedBuild     string             `json:"expectedBuild,omitempty"`
}

type wirePortPolicy struct {
	ExcludedRanges []mirror.PortRange `json:"excludedRanges"`
}

type wireStatus struct {
	Destination  string               `json:"destination"`
	State        session.SessionState `json:"state"`
	Proxy        string               `json:"proxy"`
	LoopbackMode proxy.LoopbackMode   `json:"loopbackMode,omitempty"`
	Browser      string               `json:"browser,omitempty"`
	LastError    string               `json:"lastError,omitempty"`
	Mirror       wireMirrorStatus     `json:"mirror,omitempty"`
}

type wireMirrorStatus struct {
	Enabled         bool              `json:"enabled,omitempty"`
	MirroredPorts   []uint16          `json:"mirroredPorts,omitempty"`
	ExcludedPorts   []uint16          `json:"excludedPorts,omitempty"`
	ConflictedPorts []mirror.Conflict `json:"conflictedPorts,omitempty"`
	LastError       string            `json:"lastError,omitempty"`
}

type wireResult struct {
	Session  *wireStatus  `json:"session,omitempty"`
	Sessions []wireStatus `json:"sessions,omitempty"`
}

type wireResponse struct {
	Result     wireResult      `json:"result"`
	Identity   *Identity       `json:"identity,omitempty"`
	Diagnostic string          `json:"diagnostic,omitempty"`
	Prompt     *askpass.Prompt `json:"prompt,omitempty"`
	Error      string          `json:"error,omitempty"`
}

// wireAnswer is the client's reply to one prompt.
type wireAnswer struct {
	Answer string `json:"answer,omitempty"`
	OK     bool   `json:"ok"`
}

func makeWireResult(result session.Result) wireResult {
	var wire wireResult
	if result.Session.Destination.String() != "" {
		status := makeWireStatus(result.Session)
		wire.Session = &status
	}
	for _, status := range result.Sessions {
		wire.Sessions = append(wire.Sessions, makeWireStatus(status))
	}
	return wire
}

func makeWireStatus(status session.SessionStatus) wireStatus {
	wire := wireStatus{
		Destination: status.Destination.String(), State: status.State,
		Proxy: status.Proxy.String(), LoopbackMode: status.LoopbackMode, Browser: status.Browser,
		Mirror: wireMirrorStatus{
			Enabled: status.Mirror.Enabled, MirroredPorts: status.Mirror.MirroredPorts,
			ExcludedPorts:   status.Mirror.ExcludedPorts,
			ConflictedPorts: status.Mirror.ConflictedPorts,
		},
	}
	if status.LastError != nil {
		wire.LastError = status.LastError.Error()
	}
	if status.Mirror.LastError != nil {
		wire.Mirror.LastError = status.Mirror.LastError.Error()
	}
	return wire
}

func (r wireResult) sessionResult() (session.Result, error) {
	var result session.Result
	if r.Session != nil {
		status, err := r.Session.sessionStatus()
		if err != nil {
			return session.Result{}, err
		}
		result.Session = status
	}
	for _, wire := range r.Sessions {
		status, err := wire.sessionStatus()
		if err != nil {
			return session.Result{}, err
		}
		result.Sessions = append(result.Sessions, status)
	}
	return result, nil
}

func (s wireStatus) sessionStatus() (session.SessionStatus, error) {
	destination, err := session.ParseDestination(s.Destination)
	if err != nil {
		return session.SessionStatus{}, err
	}
	proxyAddress, err := netip.ParseAddrPort(s.Proxy)
	if err != nil {
		return session.SessionStatus{}, fmt.Errorf("invalid proxy address from controller: %w", err)
	}
	status := session.SessionStatus{
		Destination: destination, State: s.State, Proxy: proxyAddress,
		LoopbackMode: s.LoopbackMode, Browser: s.Browser,
		Mirror: mirror.Status{
			Enabled: s.Mirror.Enabled, MirroredPorts: s.Mirror.MirroredPorts,
			ExcludedPorts:   s.Mirror.ExcludedPorts,
			ConflictedPorts: s.Mirror.ConflictedPorts,
		},
	}
	if s.LastError != "" {
		status.LastError = errors.New(s.LastError)
	}
	if s.Mirror.LastError != "" {
		status.Mirror.LastError = errors.New(s.Mirror.LastError)
	}
	return status, nil
}
