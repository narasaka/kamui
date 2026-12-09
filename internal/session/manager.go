package session

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/netip"
	"sort"
	"sync"
	"time"

	"github.com/narasaka/kamui/internal/browser"
	"github.com/narasaka/kamui/internal/mirror"
	"github.com/narasaka/kamui/internal/proxy"
	"github.com/narasaka/kamui/internal/ssh"
)

// Operation identifies a lifecycle command.
type Operation uint8

const (
	Ensure Operation = iota
	Status
	Stop
	Open
	StopAll
	// StopPorts stops mirroring some ports for the rest of a session.
	StopPorts
)

// Command is one request against the session lifecycle interface.
type Command struct {
	Operation         Operation
	Destination       Destination
	Browser           browser.Selection
	URLs              []string
	SkipBrowser       bool
	IdleTimeout       time.Duration
	StopBrowserOnStop bool
	LoopbackMode      proxy.LoopbackMode
	Unattended        bool
	// NoPrompts forbids OpenSSH prompts without making the request unattended.
	NoPrompts bool
	// Askpass relays OpenSSH prompts for an interactive connection.
	Askpass      *ssh.Askpass
	EnableMirror bool
	PortPolicy   *mirror.PortPolicy
	// StopPorts lists the ranges a StopPorts command adds to the session's
	// port policy.
	StopPorts   []mirror.PortRange
	Diagnostics io.Writer
}

// SessionState is the user-visible lifecycle state.
type SessionState uint8

const (
	SessionConnecting SessionState = iota
	SessionConnected
	SessionUnavailable
	SessionAuthenticationRequired
)

// SessionStatus is the observable state for one exact destination.
type SessionStatus struct {
	Destination  Destination
	State        SessionState
	Proxy        netip.AddrPort
	LoopbackMode proxy.LoopbackMode
	LastError    error
	Browser      string
	Mirror       mirror.Status
}

// ManagerOptions supplies session implementations and profile storage.
type ManagerOptions struct {
	Transport        ssh.Transport
	Browsers         *browser.Catalog
	ProfileRoot      string
	Logger           *slog.Logger
	ProxyAddresses   ProxyAddressStore
	MirrorDiscoverer mirror.Discoverer
	MirrorInterval   time.Duration
	// ReconnectDelay is the wait after the first failed background
	// reconnect. Each further failure doubles it, up to MaxReconnectDelay.
	// Zero values mean 100 milliseconds and one minute.
	ReconnectDelay    time.Duration
	MaxReconnectDelay time.Duration
	// ProbeTimeout bounds the liveness check after a wakeup. Zero means five
	// seconds.
	ProbeTimeout time.Duration
}

const (
	defaultReconnectDelay    = 100 * time.Millisecond
	defaultMaxReconnectDelay = time.Minute
	defaultProbeTimeout      = 5 * time.Second
)

// ProxyAddressStore persists one loopback proxy endpoint per exact destination.
type ProxyAddressStore interface {
	PreviousProxy(Destination) (netip.AddrPort, error)
	RememberProxy(Destination, netip.AddrPort) error
}

// Result is the outcome of a lifecycle command.
type Result struct {
	Session  SessionStatus
	Sessions []SessionStatus
}

// Manager owns all in-process host sessions.
type Manager struct {
	// mu serializes lifecycle changes. It is released while OpenSSH connects,
	// which can wait minutes for a user to answer a prompt; attempts records
	// that connection so the same destination is not connected twice.
	mu       sync.Mutex
	attempts map[string]*connectionAttempt
	// connected runs after OpenSSH connects and before mu is reacquired, and
	// waiting runs when a request starts waiting for another attempt. Tests
	// use them to reach those points deterministically.
	connected func()
	waiting   func()
	// sessionsMu guards the sessions map so status and open never wait for
	// lifecycle changes. Writers hold both locks.
	sessionsMu       sync.RWMutex
	transport        ssh.Transport
	browsers         *browser.Catalog
	profileRoot      string
	ctx              context.Context
	cancel           context.CancelFunc
	sessions         map[string]*managedSession
	closed           bool
	logger           *slog.Logger
	proxyAddresses   ProxyAddressStore
	mirrorDiscoverer mirror.Discoverer
	mirrorInterval   time.Duration
	reconnectDelay   time.Duration
	maxReconnect     time.Duration
	probeTimeout     time.Duration
}

type managedSession struct {
	mu              sync.RWMutex
	ctx             context.Context
	cancel          context.CancelFunc
	destination     Destination
	connection      *ssh.Connection
	proxy           *proxy.RunningProxy
	loopbackMode    proxy.LoopbackMode
	lastError       error
	requiresAuth    bool
	browserAdapter  browser.Adapter
	browserProfile  browser.Profile
	idleTimeout     time.Duration
	stopBrowser     bool
	reconnectPaused bool
	mirror          *mirror.Running
	// wake holds one pending wakeup for the monitor.
	wake chan struct{}
}

// NewManager creates an empty session manager.
func NewManager(transport ssh.Transport) *Manager {
	return NewManagerWithOptions(ManagerOptions{Transport: transport})
}

// NewManagerWithOptions creates a manager with browser lifecycle support.
func NewManagerWithOptions(options ManagerOptions) *Manager {
	ctx, cancel := context.WithCancel(context.Background())
	logger := options.Logger
	if logger == nil {
		logger = slog.New(slog.NewJSONHandler(io.Discard, nil))
	}
	return &Manager{
		transport:        options.Transport,
		browsers:         options.Browsers,
		profileRoot:      options.ProfileRoot,
		ctx:              ctx,
		cancel:           cancel,
		sessions:         make(map[string]*managedSession),
		attempts:         make(map[string]*connectionAttempt),
		logger:           logger,
		proxyAddresses:   options.ProxyAddresses,
		mirrorDiscoverer: options.MirrorDiscoverer,
		mirrorInterval:   options.MirrorInterval,
		reconnectDelay:   orDefault(options.ReconnectDelay, defaultReconnectDelay),
		maxReconnect:     orDefault(options.MaxReconnectDelay, defaultMaxReconnectDelay),
		probeTimeout:     orDefault(options.ProbeTimeout, defaultProbeTimeout),
	}
}

func orDefault(value, fallback time.Duration) time.Duration {
	if value == 0 {
		return fallback
	}
	return value
}

// Wake tells every session that the machine may have slept or changed
// networks. Each session checks a connected transport at once and retries a
// lost one without waiting for its backoff.
func (m *Manager) Wake(reason string) {
	m.sessionsMu.RLock()
	defer m.sessionsMu.RUnlock()
	if len(m.sessions) > 0 {
		m.logger.Info("Kamui session lifecycle", "event", "wakeup", "reason", reason)
	}
	for _, managed := range m.sessions {
		select {
		case managed.wake <- struct{}{}:
		default:
		}
	}
}

// Execute applies one lifecycle command.
func (m *Manager) Execute(ctx context.Context, command Command) (Result, error) {
	if err := ctx.Err(); err != nil {
		return Result{}, err
	}
	switch command.Operation {
	case Ensure:
		return m.ensure(ctx, command)
	case Status:
		return m.status(command.Destination)
	case Stop:
		return Result{}, m.stop(command.Destination)
	case Open:
		return m.open(ctx, command)
	case StopAll:
		return Result{}, m.stopAll()
	case StopPorts:
		return m.stopPorts(command.Destination, command.StopPorts)
	default:
		return Result{}, fmt.Errorf("unknown session operation %d", command.Operation)
	}
}

func (m *Manager) ensure(ctx context.Context, command Command) (Result, error) {
	destination := command.Destination
	if err := m.lockWithoutAttempt(ctx, destination.Key()); err != nil {
		return Result{}, err
	}
	defer m.mu.Unlock()
	if existing := m.sessions[destination.Key()]; existing != nil {
		existing.mu.RLock()
		before := existing.connection
		existing.mu.RUnlock()
		state := existing.snapshot().State
		if state == SessionUnavailable || state == SessionAuthenticationRequired {
			connection, err := m.connectUnlocked(ctx, destination, command)
			if err != nil {
				return Result{}, err
			}
			if m.sessions[destination.Key()] != existing {
				_ = connection.Close()
				return Result{}, fmt.Errorf("session for %s stopped while connecting", destination)
			}
			existing.mu.Lock()
			old := existing.connection
			if old != before && old.Snapshot().State == ssh.Connected {
				// The monitor reconnected while this attempt ran, and
				// streams may already use its connection.
				old = connection
			} else {
				existing.connection = connection
				existing.lastError = nil
				existing.requiresAuth = false
				existing.reconnectPaused = false
			}
			existing.mu.Unlock()
			_ = old.Close()
		}
		if err := m.addCapabilities(ctx, existing, command); err != nil {
			return Result{}, err
		}
		return Result{Session: existing.snapshot()}, nil
	}

	var listenAddress netip.AddrPort
	var err error
	if m.proxyAddresses != nil {
		listenAddress, err = m.proxyAddresses.PreviousProxy(destination)
		if err != nil {
			return Result{}, fmt.Errorf("read saved proxy address: %w", err)
		}
	}
	connection, err := m.connectUnlocked(ctx, destination, command)
	if err != nil {
		m.logger.Warn("Kamui session lifecycle", "event", "ssh_bootstrap_failed", "session_key", destination.Key(), "failure_kind", connectFailureKind(err))
		return Result{}, fmt.Errorf("SSH authentication or connection failed for %s: %w", destination, err)
	}
	sessionContext, cancel := context.WithCancel(m.ctx)
	managed := &managedSession{
		ctx: sessionContext, cancel: cancel, destination: destination,
		connection: connection, loopbackMode: command.LoopbackMode,
		idleTimeout: command.IdleTimeout, stopBrowser: command.StopBrowserOnStop,
		wake: make(chan struct{}, 1),
	}
	runningProxy, err := proxy.Start(m.ctx, proxy.Dialers{
		Direct: (&net.Dialer{}).DialContext,
		Remote: func(ctx context.Context, network, address string) (net.Conn, error) {
			return managed.dial(ctx, network, address)
		},
	}, proxy.Options{ListenAddress: listenAddress, LoopbackMode: command.LoopbackMode})
	if err != nil {
		_ = connection.Close()
		return Result{}, err
	}
	managed.proxy = runningProxy
	if m.proxyAddresses != nil {
		if err := m.proxyAddresses.RememberProxy(destination, runningProxy.Addr()); err != nil {
			_ = managed.close()
			return Result{}, fmt.Errorf("remember proxy address: %w", err)
		}
	}
	if err := m.addCapabilities(ctx, managed, command); err != nil {
		_ = managed.close()
		return Result{}, err
	}
	m.storeSession(destination.Key(), managed)
	m.logger.Info("Kamui session lifecycle", "event", "session_started", "session_key", destination.Key(), "browser", managed.snapshot().Browser)
	go m.monitor(managed)
	return Result{Session: managed.snapshot()}, nil
}

func (m *Manager) addCapabilities(ctx context.Context, managed *managedSession, command Command) error {
	managed.mu.RLock()
	runningMirror := managed.mirror
	hasMirror := runningMirror != nil
	hasBrowser := managed.browserAdapter != nil
	runningProxy := managed.proxy
	managed.mu.RUnlock()
	if command.EnableMirror && !hasMirror {
		discoverer := m.mirrorDiscoverer
		var initialDiagnostics *initialDiagnosticWriter
		if discoverer == nil {
			discoverer = mirror.SSHDiscoverer{SSHPath: m.transport.SSHPath}
		}
		if diagnosticDiscoverer, ok := discoverer.(mirror.DiagnosticDiscoverer); ok && command.Diagnostics != nil {
			initialDiagnostics = &initialDiagnosticWriter{writer: command.Diagnostics}
			discoverer = diagnosticDiscoverer.WithDiagnostics(initialDiagnostics)
		}
		runningMirror, err := mirror.Start(managed.ctx, managed.destination.String(), discoverer, func(ctx context.Context, network, address string) (net.Conn, error) {
			return managed.dial(ctx, network, address)
		}, mirror.Options{ReconcileInterval: m.mirrorInterval, PortPolicy: command.PortPolicy})
		if initialDiagnostics != nil {
			initialDiagnostics.Disable()
		}
		if err != nil {
			return err
		}
		managed.mu.Lock()
		managed.mirror = runningMirror
		managed.mu.Unlock()
	} else if command.EnableMirror && command.PortPolicy != nil {
		if err := runningMirror.SetPortPolicy(*command.PortPolicy); err != nil {
			return err
		}
	}
	if m.browsers != nil && !command.SkipBrowser && !hasBrowser {
		selected, err := m.browsers.Select(ctx, command.Browser)
		if err != nil {
			return err
		}
		profile, err := selected.Adapter.PrepareProfile(ctx, browser.Session{
			Key:         managed.destination.Key(),
			Proxy:       runningProxy.Addr(),
			ProfileRoot: m.profileRoot,
		}, selected.Installation)
		if err != nil {
			return err
		}
		if err := selected.Adapter.Launch(ctx, profile, command.URLs); err != nil {
			return err
		}
		managed.mu.Lock()
		managed.browserAdapter = selected.Adapter
		managed.browserProfile = profile
		managed.mu.Unlock()
	}
	return nil
}

type initialDiagnosticWriter struct {
	mu     sync.Mutex
	writer io.Writer
}

func (w *initialDiagnosticWriter) Write(value []byte) (int, error) {
	w.mu.Lock()
	defer w.mu.Unlock()
	if w.writer == nil {
		return len(value), nil
	}
	return w.writer.Write(value)
}

func (w *initialDiagnosticWriter) Disable() {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.writer = nil
}

// connectionAttempt is one OpenSSH connection in progress without mu held.
type connectionAttempt struct {
	cancel context.CancelFunc
	done   chan struct{}
	// cancelled is set under mu. A connection that succeeds after its
	// attempt was cancelled is closed instead of published.
	cancelled bool
	// stops counts, under mu, how often stop or stop-all cancelled the
	// attempt. A request waiting for it fails if a stop arrives while it
	// waits, instead of connecting again.
	stops int
}

// lockWithoutAttempt acquires mu once no connection attempt for key is in
// progress and the manager is open.
func (m *Manager) lockWithoutAttempt(ctx context.Context, key string) error {
	m.mu.Lock()
	for {
		if m.closed {
			m.mu.Unlock()
			return errors.New("session manager is closed")
		}
		attempt := m.attempts[key]
		if attempt == nil {
			return nil
		}
		// A request sent after a stop waits for cleanup and then connects.
		stopsBefore := attempt.stops
		m.mu.Unlock()
		if m.waiting != nil {
			m.waiting()
		}
		select {
		case <-attempt.done:
		case <-ctx.Done():
			return ctx.Err()
		}
		m.mu.Lock()
		// Shutdown reports itself at the top of the loop.
		if attempt.stops != stopsBefore && !m.closed {
			m.mu.Unlock()
			return errors.New("the destination was stopped while this request waited for its connection")
		}
	}
}

// connectUnlocked connects with mu released, so other destinations, stop, and
// idle expiry proceed while OpenSSH waits. The caller holds mu and has
// checked that no attempt for the destination is in progress. Stop, stop-all,
// expiry, Close, and cancellation of ctx cancel the attempt; the controller
// passes its own context, so a disconnecting client does not, although an
// open prompt then fails. On return mu is held again.
func (m *Manager) connectUnlocked(ctx context.Context, destination Destination, command Command) (*ssh.Connection, error) {
	key := destination.Key()
	attemptContext, cancel := context.WithCancel(m.ctx)
	stopWithRequest := context.AfterFunc(ctx, cancel)
	attempt := &connectionAttempt{cancel: cancel, done: make(chan struct{})}
	m.attempts[key] = attempt
	m.mu.Unlock()
	connection, err := m.connect(attemptContext, destination, command)
	stopWithRequest()
	cancel()
	if m.connected != nil {
		m.connected()
	}
	m.mu.Lock()
	// Close waits for done, so a discarded connection is closed first.
	defer func() {
		delete(m.attempts, key)
		close(attempt.done)
	}()
	if err == nil && (m.closed || attempt.cancelled) {
		_ = connection.Close()
		if m.closed {
			return nil, errors.New("session manager is closed")
		}
		return nil, fmt.Errorf("connection to %s was cancelled", destination)
	}
	return connection, err
}

// cancelAttempt cancels key's connection attempt and reports whether one was
// in progress. stopped marks a cancellation by stop or stop-all, which also
// fails requests waiting for the attempt. The caller holds mu.
func (m *Manager) cancelAttempt(key string, stopped bool) bool {
	attempt := m.attempts[key]
	if attempt != nil {
		attempt.cancelled = true
		if stopped {
			attempt.stops++
		}
		attempt.cancel()
	}
	return attempt != nil
}

func (m *Manager) connect(ctx context.Context, destination Destination, command Command) (*ssh.Connection, error) {
	if command.Unattended {
		return m.transport.ConnectUnattended(ctx, destination.String())
	}
	transport := m.transport
	if command.Diagnostics != nil {
		transport.Stderr = command.Diagnostics
	}
	transport.Askpass = command.Askpass
	transport.NoPrompts = command.NoPrompts
	return transport.Connect(ctx, destination.String())
}

func (m *Manager) open(ctx context.Context, command Command) (Result, error) {
	m.sessionsMu.RLock()
	managed := m.sessions[command.Destination.Key()]
	m.sessionsMu.RUnlock()
	if managed == nil {
		return Result{}, fmt.Errorf("no Kamui session for %s", command.Destination)
	}
	managed.mu.RLock()
	adapter := managed.browserAdapter
	profile := managed.browserProfile
	managed.mu.RUnlock()
	if adapter == nil {
		return Result{}, fmt.Errorf("session for %s has no development browser", command.Destination)
	}
	if err := adapter.Open(ctx, profile, command.URLs); err != nil {
		return Result{}, err
	}
	return Result{Session: managed.snapshot()}, nil
}

func (m *Manager) status(destination Destination) (Result, error) {
	m.sessionsMu.RLock()
	defer m.sessionsMu.RUnlock()
	if destination.String() == "" {
		result := Result{Sessions: make([]SessionStatus, 0, len(m.sessions))}
		for _, managed := range m.sessions {
			result.Sessions = append(result.Sessions, managed.snapshot())
		}
		sort.Slice(result.Sessions, func(i, j int) bool {
			return result.Sessions[i].Destination.String() < result.Sessions[j].Destination.String()
		})
		return result, nil
	}
	managed := m.sessions[destination.Key()]
	if managed == nil {
		return Result{}, fmt.Errorf("no Kamui session for %s", destination)
	}
	return Result{Session: managed.snapshot()}, nil
}

// NoSessionError reports that destination has no session. Its text crosses
// the controller socket, so callers compare messages, not values.
func NoSessionError(destination Destination) error {
	return fmt.Errorf("no Kamui session for %s", destination)
}

// NotMirroringError reports that destination's session mirrors no ports.
func NotMirroringError(destination Destination) error {
	return fmt.Errorf("%s does not mirror ports", destination)
}

// stopPorts excludes ranges from a running mirror on top of its current
// policy. They stay excluded until the session stops or another mirror
// command replaces the policy.
func (m *Manager) stopPorts(destination Destination, ranges []mirror.PortRange) (Result, error) {
	if len(ranges) == 0 {
		return Result{}, fmt.Errorf("no ports to stop")
	}
	m.sessionsMu.RLock()
	managed := m.sessions[destination.Key()]
	m.sessionsMu.RUnlock()
	if managed == nil {
		return Result{}, NoSessionError(destination)
	}
	managed.mu.RLock()
	runningMirror := managed.mirror
	managed.mu.RUnlock()
	if runningMirror == nil {
		return Result{}, NotMirroringError(destination)
	}
	if err := runningMirror.ExcludePorts(ranges); err != nil {
		return Result{}, err
	}
	m.logger.Info("Kamui session lifecycle", "event", "ports_stopped", "session_key", destination.Key(), "ranges", len(ranges))
	return Result{Session: managed.snapshot()}, nil
}

func (m *Manager) stopAll() error {
	m.mu.Lock()
	defer m.mu.Unlock()
	for key := range m.attempts {
		m.cancelAttempt(key, true)
	}
	var joined error
	for key, managed := range m.sessions {
		joined = errors.Join(joined, managed.close())
		m.removeSession(key)
	}
	return joined
}

func (m *Manager) stop(destination Destination) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	key := destination.Key()
	cancelled := m.cancelAttempt(key, true)
	managed := m.sessions[key]
	if managed == nil {
		if cancelled {
			return nil
		}
		return fmt.Errorf("no Kamui session for %s", destination)
	}
	m.removeSession(key)
	m.logger.Info("Kamui session lifecycle", "event", "session_stopped", "session_key", key)
	return managed.close()
}

func (s *managedSession) snapshot() SessionStatus {
	s.mu.RLock()
	defer s.mu.RUnlock()
	transport := s.connection.Snapshot()
	state := SessionUnavailable
	if s.requiresAuth {
		state = SessionAuthenticationRequired
	} else if transport.State == ssh.Connected {
		state = SessionConnected
	} else if transport.State == ssh.Connecting {
		state = SessionConnecting
	}
	status := SessionStatus{
		Destination:  s.destination,
		State:        state,
		Proxy:        s.proxy.Addr(),
		LoopbackMode: s.loopbackMode,
		LastError:    errors.Join(transport.Error, s.lastError),
	}
	if s.browserAdapter != nil {
		status.Browser = s.browserAdapter.ID()
	}
	if s.mirror != nil {
		status.Mirror = s.mirror.Status()
	}
	return status
}

func (s *managedSession) dial(ctx context.Context, network, address string) (net.Conn, error) {
	s.mu.RLock()
	connection := s.connection
	s.mu.RUnlock()
	return connection.DialContext(ctx, network, address)
}

func (s *managedSession) close() error {
	s.mu.RLock()
	runningProxy := s.proxy
	adapter := s.browserAdapter
	profile := s.browserProfile
	stopBrowser := s.stopBrowser
	runningMirror := s.mirror
	s.mu.RUnlock()
	var browserErr error
	if stopBrowser && adapter != nil {
		if closer, ok := adapter.(interface {
			Close(context.Context, browser.Profile) error
		}); ok {
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			browserErr = closer.Close(ctx, profile)
			cancel()
		}
	}
	// Cancel under the lock that publishes reconnects, so a reconnect either
	// lands before this reads the connection or sees the cancellation and
	// closes its own.
	s.mu.Lock()
	s.cancel()
	connection := s.connection
	s.mu.Unlock()
	var mirrorErr error
	if runningMirror != nil {
		mirrorErr = runningMirror.Close()
	}
	return errors.Join(browserErr, mirrorErr, runningProxy.Close(), connection.Close())
}

// monitor expires idle sessions and restores lost transports. It retries a
// transient failure until it succeeds, waiting longer after each failure up
// to maxReconnect. A wakeup checks a connected transport and makes the next
// retry immediate. An authentication or configuration failure pauses retries
// until the user runs Kamui again.
func (m *Manager) monitor(managed *managedSession) {
	ticker := time.NewTicker(50 * time.Millisecond)
	defer ticker.Stop()
	delay := m.reconnectDelay
	var retryAt time.Time
	for {
		woke := false
		select {
		case <-managed.ctx.Done():
			return
		case <-ticker.C:
		case <-managed.wake:
			woke = true
		}
		activity := managed.proxy.Activity()
		if managed.idleTimeout > 0 && activity.Connections == 0 && time.Since(activity.LastActivity) >= managed.idleTimeout {
			m.expire(managed)
			return
		}
		if woke {
			delay = m.reconnectDelay
			retryAt = time.Time{}
		}
		// Read the connection before its state, so a foreground ensure that
		// publishes after this either shows as connected or as a changed
		// connection below.
		managed.mu.RLock()
		previous := managed.connection
		managed.mu.RUnlock()
		switch managed.snapshot().State {
		case SessionConnected:
			// A foreground reconnect may have ended an outage, so the next
			// one starts its backoff afresh.
			delay = m.reconnectDelay
			retryAt = time.Time{}
			if woke {
				m.probe(managed)
			}
			continue
		case SessionUnavailable:
		default:
			continue
		}
		managed.mu.RLock()
		reconnectPaused := managed.reconnectPaused
		managed.mu.RUnlock()
		if reconnectPaused || time.Now().Before(retryAt) {
			continue
		}

		m.logger.Info("Kamui session lifecycle", "event", "ssh_reconnect_attempt", "session_key", managed.destination.Key())
		connection, err := m.transport.ConnectUnattended(managed.ctx, managed.destination.String())
		managed.mu.Lock()
		if managed.ctx.Err() != nil || managed.connection != previous {
			// The session stopped, or a foreground ensure replaced the
			// connection, while this attempt ran. Its result no longer applies.
			stopped := managed.ctx.Err() != nil
			managed.mu.Unlock()
			if err == nil {
				_ = connection.Close()
			}
			if stopped {
				return
			}
			continue
		}
		if err == nil {
			managed.connection = connection
			managed.lastError = nil
			managed.reconnectPaused = false
			managed.mu.Unlock()
			_ = previous.Close()
			m.logger.Info("Kamui session lifecycle", "event", "ssh_reconnected", "session_key", managed.destination.Key())
			delay = m.reconnectDelay
			retryAt = time.Time{}
			continue
		}
		managed.lastError = err
		var connectError *ssh.ConnectError
		if errors.As(err, &connectError) && connectError.Kind != ssh.TransientFailure {
			managed.requiresAuth = true
			managed.reconnectPaused = true
			managed.mu.Unlock()
			m.logger.Warn("Kamui session lifecycle", "event", "ssh_authentication_required", "session_key", managed.destination.Key(), "failure_kind", connectFailureKind(err))
			continue
		}
		managed.mu.Unlock()
		m.logger.Info("Kamui session lifecycle", "event", "ssh_reconnect_scheduled", "session_key", managed.destination.Key(), "delay", delay.String())
		retryAt = time.Now().Add(delay)
		delay = min(delay*2, m.maxReconnect)
	}
}

// probe closes a connected transport that no longer answers, or whose local
// SOCKS listener fails, so the monitor replaces it now instead of after
// OpenSSH's server-alive limit.
func (m *Manager) probe(managed *managedSession) {
	managed.mu.RLock()
	connection := managed.connection
	managed.mu.RUnlock()
	err := connection.Probe(managed.ctx, m.probeTimeout)
	if err == nil || managed.ctx.Err() != nil {
		return
	}
	m.logger.Warn("Kamui session lifecycle", "event", "ssh_unresponsive", "session_key", managed.destination.Key())
	managed.mu.Lock()
	managed.lastError = err
	managed.mu.Unlock()
	_ = connection.Close()
}

func (m *Manager) expire(managed *managedSession) {
	m.mu.Lock()
	key := managed.destination.Key()
	if m.sessions[key] != managed {
		m.mu.Unlock()
		return
	}
	m.removeSession(key)
	m.cancelAttempt(key, false)
	m.mu.Unlock()
	m.logger.Info("Kamui session lifecycle", "event", "session_expired", "session_key", key)
	_ = managed.close()
}

func connectFailureKind(err error) string {
	var connectError *ssh.ConnectError
	if !errors.As(err, &connectError) {
		return "unknown"
	}
	switch connectError.Kind {
	case ssh.AuthenticationFailure:
		return "authentication"
	case ssh.ConfigurationFailure:
		return "configuration"
	default:
		return "transient"
	}
}

// Close stops all proxies and child processes.
// It returns after in-flight connection attempts have stopped their OpenSSH
// children, so none outlives the controller.
func (m *Manager) Close() error {
	m.mu.Lock()
	if m.closed {
		m.mu.Unlock()
		return nil
	}
	m.closed = true
	m.cancel()
	var joined error
	for key, managed := range m.sessions {
		joined = errors.Join(joined, managed.close())
		m.removeSession(key)
	}
	attempts := make([]chan struct{}, 0, len(m.attempts))
	for key, attempt := range m.attempts {
		m.cancelAttempt(key, true)
		attempts = append(attempts, attempt.done)
	}
	m.mu.Unlock()
	// Attempts reacquire mu to finish, so wait without holding it.
	for _, done := range attempts {
		<-done
	}
	return joined
}

// storeSession and removeSession change the map; callers hold mu.
func (m *Manager) storeSession(key string, managed *managedSession) {
	m.sessionsMu.Lock()
	defer m.sessionsMu.Unlock()
	m.sessions[key] = managed
}

func (m *Manager) removeSession(key string) {
	m.sessionsMu.Lock()
	defer m.sessionsMu.Unlock()
	delete(m.sessions, key)
}
