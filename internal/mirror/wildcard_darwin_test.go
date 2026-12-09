package mirror

import (
	"fmt"
	"net"
	"testing"
)

func TestWildcardProbeIgnoresLoopbackListeners(t *testing.T) {
	t.Parallel()

	ipv4, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ipv4.Close() })
	port := uint16(ipv4.Addr().(*net.TCPAddr).Port)
	ipv6, err := net.Listen("tcp6", net.JoinHostPort("::1", fmt.Sprint(port)))
	if err != nil {
		t.Skipf("IPv6 loopback is unavailable: %v", err)
	}
	t.Cleanup(func() { _ = ipv6.Close() })

	if address, err := wildcardOwner(port); err != nil {
		t.Fatalf("wildcardOwner(%d) = %q, %v with only loopback listeners", port, address, err)
	}
}

func TestWildcardProbeIgnoresConnectionsOnThePort(t *testing.T) {
	t.Parallel()

	server, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = server.Close() })
	accepted := make(chan net.Conn, 1)
	go func() {
		connection, err := server.Accept()
		if err == nil {
			accepted <- connection
		}
	}()
	free, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	local := free.Addr().(*net.TCPAddr)
	_ = free.Close()
	client, err := (&net.Dialer{LocalAddr: local}).Dial("tcp4", server.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	remote := <-accepted
	t.Cleanup(func() { _ = remote.Close() })
	port := uint16(local.Port)

	if address, err := wildcardOwner(port); err != nil {
		t.Fatalf("wildcardOwner(%d) = %q, %v with a connection from the port", port, address, err)
	}
	// Closing the client first leaves its end in TIME_WAIT.
	if err := client.Close(); err != nil {
		t.Fatal(err)
	}
	_ = remote.Close()
	if address, err := wildcardOwner(port); err != nil {
		t.Fatalf("wildcardOwner(%d) = %q, %v with the port in TIME_WAIT", port, address, err)
	}
}
