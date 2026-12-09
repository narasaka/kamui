package session_test

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/narasaka/kamui/internal/browser"
	"github.com/narasaka/kamui/internal/mirror"
	"github.com/narasaka/kamui/internal/proxy"
	"github.com/narasaka/kamui/internal/session"
	"github.com/narasaka/kamui/internal/ssh"
	"github.com/narasaka/kamui/internal/state"
)

func TestManagerEnsuresAndReusesOneNetworkingSession(t *testing.T) {
	t.Parallel()

	launcher := &managerLauncher{}
	manager := session.NewManager(ssh.Transport{Launcher: launcher, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")

	first, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination})
	if err != nil {
		t.Fatalf("first ensure: %v", err)
	}
	second, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination})
	if err != nil {
		t.Fatalf("second ensure: %v", err)
	}
	if first.Session.Proxy != second.Session.Proxy {
		t.Fatalf("proxy changed from %s to %s", first.Session.Proxy, second.Session.Proxy)
	}
	if !first.Session.Proxy.Addr().IsLoopback() {
		t.Fatalf("proxy address = %s, want loopback", first.Session.Proxy)
	}
	if got := launcher.startCount(); got != 1 {
		t.Fatalf("OpenSSH starts = %d, want 1", got)
	}

	status, err := manager.Execute(context.Background(), session.Command{Operation: session.Status, Destination: destination})
	if err != nil {
		t.Fatal(err)
	}
	if status.Session.State != session.SessionConnected {
		t.Fatalf("session state = %v, want connected", status.Session.State)
	}
}

func TestManagerKeepsInitialLoopbackModeWhenReusingSession(t *testing.T) {
	t.Parallel()

	manager := session.NewManager(ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	first, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, LoopbackMode: proxy.LocalFirst,
	})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, LoopbackMode: proxy.RemoteOnly,
	}); err != nil {
		t.Fatal(err)
	}
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		_, _ = io.WriteString(w, "local response")
	}))
	t.Cleanup(backend.Close)
	backendURL, _ := url.Parse(backend.URL)
	proxyURL, _ := url.Parse("http://" + first.Session.Proxy.String())
	client := &http.Client{Transport: &http.Transport{Proxy: http.ProxyURL(proxyURL)}}

	response, err := client.Get("http://localhost:" + backendURL.Port())
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = response.Body.Close() }()
	body, err := io.ReadAll(response.Body)
	if err != nil {
		t.Fatal(err)
	}
	if string(body) != "local response" {
		t.Fatalf("body = %q, want reused local-first session", body)
	}
}

func TestManagerReusesPersistedProxyAddressAfterRestart(t *testing.T) {
	t.Parallel()

	layout := state.NewLayout(t.TempDir())
	destination, _ := session.ParseDestination("reyna")
	start := func() (*session.Manager, netip.AddrPort) {
		manager := session.NewManagerWithOptions(session.ManagerOptions{
			Transport:      ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second},
			ProxyAddresses: layout,
		})
		result, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination})
		if err != nil {
			_ = manager.Close()
			t.Fatal(err)
		}
		return manager, result.Session.Proxy
	}
	firstManager, first := start()
	if err := firstManager.Close(); err != nil {
		t.Fatal(err)
	}
	secondManager, second := start()
	t.Cleanup(func() { _ = secondManager.Close() })
	if second != first {
		t.Fatalf("proxy after restart = %s, want persisted %s", second, first)
	}
}

func TestManagerWritesStructuredLifecycleLogsWithoutRawDestination(t *testing.T) {
	t.Parallel()

	var logs bytes.Buffer
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport: ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second},
		Logger:    slog.New(slog.NewJSONHandler(&logs, nil)),
	})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("narasaka@private.example.com")
	if _, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination}); err != nil {
		t.Fatal(err)
	}
	if _, err := manager.Execute(context.Background(), session.Command{Operation: session.Stop, Destination: destination}); err != nil {
		t.Fatal(err)
	}
	got := logs.String()
	if !strings.Contains(got, `"event":"session_started"`) || !strings.Contains(got, `"session_key":`) {
		t.Fatalf("structured logs = %q, want session event and safe key", got)
	}
	if strings.Contains(got, destination.String()) {
		t.Fatalf("structured logs exposed raw destination: %q", got)
	}
}

func TestManagerStopsReconnectsWhenAuthenticationNeedsUser(t *testing.T) {
	t.Parallel()

	launcher := &authenticationLauncher{}
	manager := session.NewManager(ssh.Transport{Launcher: launcher, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	if _, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination}); err != nil {
		t.Fatal(err)
	}
	launcher.terminateConnected()

	deadline := time.Now().Add(2 * time.Second)
	for {
		status, err := manager.Execute(context.Background(), session.Command{Operation: session.Status, Destination: destination})
		if err == nil && status.Session.State == session.SessionAuthenticationRequired {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("state = %v, error %v; want authentication required", status.Session.State, err)
		}
		time.Sleep(20 * time.Millisecond)
	}
	time.Sleep(200 * time.Millisecond)
	if got := launcher.count(); got != 2 {
		t.Fatalf("OpenSSH starts = %d, want initial plus one authentication failure", got)
	}
	launcher.allowAuthentication()
	result, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination})
	if err != nil {
		t.Fatalf("interactive rerun after authentication: %v", err)
	}
	if result.Session.State != session.SessionConnected || launcher.count() != 3 {
		t.Fatalf("rerun state=%v starts=%d, want connected after third start", result.Session.State, launcher.count())
	}
	launcher.terminateConnected()
	deadline = time.Now().Add(2 * time.Second)
	for launcher.count() < 4 && time.Now().Before(deadline) {
		time.Sleep(20 * time.Millisecond)
	}
	if got := launcher.count(); got != 4 {
		t.Fatalf("OpenSSH starts after second disconnect = %d, want monitor to reconnect", got)
	}
}

func TestManagerUsesUnattendedSSHForHookActivation(t *testing.T) {
	t.Parallel()

	launcher := &managerLauncher{}
	manager := session.NewManager(ssh.Transport{Launcher: launcher, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, Unattended: true,
	}); err != nil {
		t.Fatal(err)
	}
	arguments := launcher.lastArgs()
	found := false
	for index := 0; index+1 < len(arguments); index++ {
		if arguments[index] == "-o" && arguments[index+1] == "BatchMode=yes" {
			found = true
		}
	}
	if !found {
		t.Fatalf("OpenSSH args = %v, want BatchMode=yes", arguments)
	}
}

func TestManagerLaunchesSelectedBrowserAndOpensURLsInItsProfile(t *testing.T) {
	t.Parallel()

	root := t.TempDir()
	executable := filepath.Join(root, "chrome")
	if err := os.WriteFile(executable, []byte("browser"), 0o700); err != nil {
		t.Fatal(err)
	}
	browserLauncher := &sessionBrowserLauncher{}
	catalog := browser.NewCatalog([]browser.Adapter{
		browser.NewChromiumAdapter("chrome", []string{executable}, browserLauncher),
	})
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport:   ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second},
		Browsers:    catalog,
		ProfileRoot: filepath.Join(root, "profiles"),
	})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	ensured, err := manager.Execute(context.Background(), session.Command{
		Operation:   session.Ensure,
		Destination: destination,
		Browser:     browser.Selection{Explicit: "chrome"},
	})
	if err != nil {
		t.Fatalf("ensure: %v", err)
	}
	if ensured.Session.Browser != "chrome" {
		t.Fatalf("browser = %q, want chrome", ensured.Session.Browser)
	}
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination,
		Browser: browser.Selection{Explicit: "chrome"},
	}); err != nil {
		t.Fatalf("repeated ensure: %v", err)
	}
	if got := browserLauncher.count(); got != 1 {
		t.Fatalf("browser launches after repeated ensure = %d, want 1", got)
	}
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation:   session.Open,
		Destination: destination,
		URLs:        []string{"http://localhost:3003"},
	}); err != nil {
		t.Fatalf("open: %v", err)
	}
	if got := browserLauncher.count(); got != 2 {
		t.Fatalf("browser launches = %d, want initial launch plus open", got)
	}
}

func TestManagerAddsBrowserAfterMirrorCreatedSession(t *testing.T) {
	t.Parallel()

	root := t.TempDir()
	executable := filepath.Join(root, "chrome")
	if err := os.WriteFile(executable, []byte("browser"), 0o700); err != nil {
		t.Fatal(err)
	}
	browserLauncher := &sessionBrowserLauncher{}
	catalog := browser.NewCatalog([]browser.Adapter{
		browser.NewChromiumAdapter("chrome", []string{executable}, browserLauncher),
	})
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport:        ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second},
		Browsers:         catalog,
		ProfileRoot:      filepath.Join(root, "profiles"),
		MirrorDiscoverer: staticDiscoverer{},
		MirrorInterval:   10 * time.Millisecond,
	})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	first, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, EnableMirror: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	if first.Session.Browser != "" || !first.Session.Mirror.Enabled || browserLauncher.count() != 0 {
		t.Fatalf("mirror-created session = %#v, launches=%d", first.Session, browserLauncher.count())
	}
	second, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, Browser: browser.Selection{Explicit: "chrome"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if second.Session.Browser != "chrome" || !second.Session.Mirror.Enabled || browserLauncher.count() != 1 {
		t.Fatalf("composed session = %#v, launches=%d", second.Session, browserLauncher.count())
	}
	if second.Session.Proxy != first.Session.Proxy {
		t.Fatalf("proxy changed from %s to %s while adding browser", first.Session.Proxy, second.Session.Proxy)
	}
}

func TestManagerAddsMirrorToBrowserSessionWithoutRelaunching(t *testing.T) {
	t.Parallel()

	root := t.TempDir()
	executable := filepath.Join(root, "chrome")
	if err := os.WriteFile(executable, []byte("browser"), 0o700); err != nil {
		t.Fatal(err)
	}
	browserLauncher := &sessionBrowserLauncher{}
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport: ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second},
		Browsers: browser.NewCatalog([]browser.Adapter{
			browser.NewChromiumAdapter("chrome", []string{executable}, browserLauncher),
		}),
		ProfileRoot:      filepath.Join(root, "profiles"),
		MirrorDiscoverer: staticDiscoverer{},
		MirrorInterval:   10 * time.Millisecond,
	})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	first, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, Browser: browser.Selection{Explicit: "chrome"},
	})
	if err != nil {
		t.Fatal(err)
	}
	second, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, EnableMirror: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !second.Session.Mirror.Enabled || second.Session.Browser != "chrome" || browserLauncher.count() != 1 {
		t.Fatalf("composed session = %#v, launches=%d", second.Session, browserLauncher.count())
	}
	if second.Session.Proxy != first.Session.Proxy {
		t.Fatalf("proxy changed from %s to %s while adding mirror", first.Session.Proxy, second.Session.Proxy)
	}
}

func TestManagerUpdatesPortPolicyOnExistingMirror(t *testing.T) {
	t.Parallel()

	port := availableDualStackPort(t)
	launcher := &managerLauncher{}
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport:        ssh.Transport{Launcher: launcher, ReadinessTimeout: time.Second},
		MirrorDiscoverer: staticDiscoverer{ports: []uint16{port}},
		MirrorInterval:   time.Hour,
	})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	excluded := mirror.NewPortPolicy([]mirror.PortRange{{Start: port, End: port}})
	first, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, EnableMirror: true, PortPolicy: &excluded,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(first.Session.Mirror.ExcludedPorts, []uint16{port}) {
		t.Fatalf("initial mirror status = %#v, want port %d excluded", first.Session.Mirror, port)
	}

	included := mirror.NewPortPolicy(nil)
	second, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, EnableMirror: true, PortPolicy: &included,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(second.Session.Mirror.MirroredPorts, []uint16{port}) || len(second.Session.Mirror.ExcludedPorts) != 0 {
		t.Fatalf("updated mirror status = %#v, want port %d mirrored", second.Session.Mirror, port)
	}
	if second.Session.Proxy != first.Session.Proxy || launcher.startCount() != 1 {
		t.Fatalf("policy update recreated session: proxies %s and %s, SSH starts %d", first.Session.Proxy, second.Session.Proxy, launcher.startCount())
	}

	third, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, EnableMirror: true, PortPolicy: &excluded,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(third.Session.Mirror.ExcludedPorts, []uint16{port}) || len(third.Session.Mirror.MirroredPorts) != 0 {
		t.Fatalf("second policy update = %#v, want port %d excluded again", third.Session.Mirror, port)
	}
	listeners := claimDualStackPort(t, port)
	for _, listener := range listeners {
		_ = listener.Close()
	}
}

func TestManagerStopsPortsOnRunningMirrorOnly(t *testing.T) {
	t.Parallel()

	port := availableDualStackPort(t)
	launcher := &managerLauncher{}
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport:        ssh.Transport{Launcher: launcher, ReadinessTimeout: time.Second},
		MirrorDiscoverer: staticDiscoverer{ports: []uint16{port}},
		MirrorInterval:   time.Hour,
	})
	t.Cleanup(func() { _ = manager.Close() })
	stop := func(name string) (session.Result, error) {
		destination, _ := session.ParseDestination(name)
		return manager.Execute(context.Background(), session.Command{
			Operation: session.StopPorts, Destination: destination,
			StopPorts: []mirror.PortRange{{Start: port, End: port}},
		})
	}
	if _, err := stop("reyna"); fmt.Sprint(err) != "no Kamui session for reyna" {
		t.Fatalf("stopping a port without a session: %v", err)
	}
	browserOnly, _ := session.ParseDestination("pi")
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: browserOnly, SkipBrowser: true,
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := stop("pi"); fmt.Sprint(err) != "pi does not mirror ports" {
		t.Fatalf("stopping a port without a mirror: %v", err)
	}

	destination, _ := session.ParseDestination("reyna")
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, SkipBrowser: true, EnableMirror: true,
	}); err != nil {
		t.Fatal(err)
	}
	result, err := stop("reyna")
	if err != nil {
		t.Fatal(err)
	}
	if len(result.Session.Mirror.MirroredPorts) != 0 || !slices.Equal(result.Session.Mirror.ExcludedPorts, []uint16{port}) {
		t.Fatalf("mirror after stopping port %d = %#v", port, result.Session.Mirror)
	}
	if launcher.startCount() != 2 {
		t.Fatalf("SSH starts = %d, want one per session", launcher.startCount())
	}
}

type staticDiscoverer struct{ ports []uint16 }

func (d staticDiscoverer) ListeningPorts(context.Context, string) ([]uint16, error) {
	return append([]uint16(nil), d.ports...), nil
}

var _ mirror.Discoverer = staticDiscoverer{}

func availableDualStackPort(t *testing.T) uint16 {
	t.Helper()
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	port := uint16(listener.Addr().(*net.TCPAddr).Port)
	if err := listener.Close(); err != nil {
		t.Fatal(err)
	}
	probe, err := net.Listen("tcp6", net.JoinHostPort("::1", fmt.Sprint(port)))
	if err != nil {
		t.Skipf("IPv6 loopback is unavailable: %v", err)
	}
	_ = probe.Close()
	return port
}

func claimDualStackPort(t *testing.T, port uint16) []net.Listener {
	t.Helper()
	portText := fmt.Sprint(port)
	ipv4, err := net.Listen("tcp4", net.JoinHostPort("127.0.0.1", portText))
	if err != nil {
		t.Fatalf("claim released IPv4 port %d: %v", port, err)
	}
	ipv6, err := net.Listen("tcp6", net.JoinHostPort("::1", portText))
	if err != nil {
		_ = ipv4.Close()
		t.Fatalf("claim released IPv6 port %d: %v", port, err)
	}
	return []net.Listener{ipv4, ipv6}
}

func TestManagerStopsDedicatedBrowserWhenConfigured(t *testing.T) {
	t.Parallel()

	root := t.TempDir()
	executable := filepath.Join(root, "chrome")
	if err := os.WriteFile(executable, []byte("browser"), 0o700); err != nil {
		t.Fatal(err)
	}
	browserLauncher := &sessionBrowserLauncher{}
	catalog := browser.NewCatalog([]browser.Adapter{
		browser.NewChromiumAdapter("chrome", []string{executable}, browserLauncher),
	})
	manager := session.NewManagerWithOptions(session.ManagerOptions{
		Transport:   ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second},
		Browsers:    catalog,
		ProfileRoot: filepath.Join(root, "profiles"),
	})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination,
		Browser: browser.Selection{Explicit: "chrome"}, StopBrowserOnStop: true,
	}); err != nil {
		t.Fatal(err)
	}
	if _, err := manager.Execute(context.Background(), session.Command{Operation: session.Stop, Destination: destination}); err != nil {
		t.Fatal(err)
	}
	if got := browserLauncher.stopCount(); got != 1 {
		t.Fatalf("browser stops = %d, want 1", got)
	}
}

func TestManagerReconnectsAfterTransientSSHExit(t *testing.T) {
	t.Parallel()

	launcher := &managerLauncher{}
	manager := session.NewManager(ssh.Transport{Launcher: launcher, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	if _, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination}); err != nil {
		t.Fatal(err)
	}
	launcher.terminateFirst()

	deadline := time.Now().Add(3 * time.Second)
	for {
		status, err := manager.Execute(context.Background(), session.Command{Operation: session.Status, Destination: destination})
		if err == nil && status.Session.State == session.SessionConnected && launcher.startCount() == 2 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("session did not reconnect: state=%v starts=%d error=%v", status.Session.State, launcher.startCount(), err)
		}
		time.Sleep(20 * time.Millisecond)
	}
}

func TestManagerListsAndStopsAllSessions(t *testing.T) {
	t.Parallel()

	manager := session.NewManager(ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	for _, raw := range []string{"zeta", "alpha"} {
		destination, _ := session.ParseDestination(raw)
		if _, err := manager.Execute(context.Background(), session.Command{Operation: session.Ensure, Destination: destination}); err != nil {
			t.Fatal(err)
		}
	}
	listed, err := manager.Execute(context.Background(), session.Command{Operation: session.Status})
	if err != nil {
		t.Fatal(err)
	}
	if len(listed.Sessions) != 2 || listed.Sessions[0].Destination.String() != "alpha" || listed.Sessions[1].Destination.String() != "zeta" {
		t.Fatalf("listed sessions = %#v, want alpha then zeta", listed.Sessions)
	}
	if _, err := manager.Execute(context.Background(), session.Command{Operation: session.StopAll}); err != nil {
		t.Fatalf("stop all: %v", err)
	}
	listed, err = manager.Execute(context.Background(), session.Command{Operation: session.Status})
	if err != nil || len(listed.Sessions) != 0 {
		t.Fatalf("sessions after stop all = %#v, error %v", listed.Sessions, err)
	}
}

func TestManagerExpiresSessionAfterConfiguredProxyIdleTimeout(t *testing.T) {
	t.Parallel()

	manager := session.NewManager(ssh.Transport{Launcher: &managerLauncher{}, ReadinessTimeout: time.Second})
	t.Cleanup(func() { _ = manager.Close() })
	destination, _ := session.ParseDestination("reyna")
	if _, err := manager.Execute(context.Background(), session.Command{
		Operation: session.Ensure, Destination: destination, IdleTimeout: 150 * time.Millisecond,
	}); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(2 * time.Second)
	for {
		_, err := manager.Execute(context.Background(), session.Command{Operation: session.Status, Destination: destination})
		if err != nil && strings.Contains(err.Error(), "no Kamui session") {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("session did not expire after idle timeout")
		}
		time.Sleep(20 * time.Millisecond)
	}
}

type managerLauncher struct {
	mu        sync.Mutex
	starts    int
	processes []*managerProcess
	requests  []ssh.StartRequest
}

func (l *managerLauncher) Start(request ssh.StartRequest) (ssh.Process, error) {
	var address string
	for index, argument := range request.Args {
		if argument == "-D" && index+1 < len(request.Args) {
			address = request.Args[index+1]
		}
	}
	listener, err := net.Listen("tcp4", address)
	if err != nil {
		return nil, err
	}
	process := &managerProcess{listener: listener, done: make(chan struct{})}
	l.mu.Lock()
	l.starts++
	l.processes = append(l.processes, process)
	l.requests = append(l.requests, request)
	l.mu.Unlock()
	go func() {
		for {
			connection, err := listener.Accept()
			if err != nil {
				return
			}
			_ = connection.Close()
		}
	}()
	return process, nil
}

func (l *managerLauncher) lastArgs() []string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return append([]string(nil), l.requests[len(l.requests)-1].Args...)
}

func (l *managerLauncher) terminateFirst() {
	l.mu.Lock()
	process := l.processes[0]
	l.mu.Unlock()
	_ = process.Kill()
}

func (l *managerLauncher) startCount() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.starts
}

type managerProcess struct {
	listener net.Listener
	done     chan struct{}
	once     sync.Once
}

type sessionBrowserLauncher struct {
	mu    sync.Mutex
	calls int
	stops int
}

type authenticationLauncher struct {
	mu            sync.Mutex
	starts        int
	process       *managerProcess
	authenticated bool
}

func (l *authenticationLauncher) Start(request ssh.StartRequest) (ssh.Process, error) {
	l.mu.Lock()
	l.starts++
	starts := l.starts
	l.mu.Unlock()
	if starts > 1 && !l.isAuthenticated() {
		_, _ = io.WriteString(request.Stderr, "Permission denied (publickey).\n")
		return authExitedProcess{}, nil
	}
	var address string
	for index, argument := range request.Args {
		if argument == "-D" && index+1 < len(request.Args) {
			address = request.Args[index+1]
		}
	}
	listener, err := net.Listen("tcp4", address)
	if err != nil {
		return nil, err
	}
	process := &managerProcess{listener: listener, done: make(chan struct{})}
	l.mu.Lock()
	l.process = process
	l.mu.Unlock()
	go func() {
		for {
			connection, err := listener.Accept()
			if err != nil {
				return
			}
			_ = connection.Close()
		}
	}()
	return process, nil
}

func (l *authenticationLauncher) isAuthenticated() bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.authenticated
}

func (l *authenticationLauncher) allowAuthentication() {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.authenticated = true
}

func (l *authenticationLauncher) terminateConnected() {
	l.mu.Lock()
	process := l.process
	l.mu.Unlock()
	_ = process.Kill()
}

func (l *authenticationLauncher) count() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.starts
}

type authExitedProcess struct{}

func (authExitedProcess) Wait() error            { return errors.New("exit status 255") }
func (authExitedProcess) Signal(os.Signal) error { return os.ErrProcessDone }
func (authExitedProcess) Kill() error            { return os.ErrProcessDone }

func (l *sessionBrowserLauncher) Launch(context.Context, string, []string) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.calls++
	return nil
}

func (l *sessionBrowserLauncher) count() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.calls
}

func (l *sessionBrowserLauncher) Stop(context.Context, string, []string) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.stops++
	return nil
}

func (l *sessionBrowserLauncher) stopCount() int {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.stops
}

func (p *managerProcess) Wait() error {
	<-p.done
	return nil
}

func (p *managerProcess) Signal(os.Signal) error { return p.Kill() }

func (p *managerProcess) Kill() error {
	var err error
	p.once.Do(func() {
		close(p.done)
		err = p.listener.Close()
	})
	return err
}
