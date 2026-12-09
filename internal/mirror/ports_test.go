package mirror

import (
	"net"
	"testing"
)

// FreePort lets the external tests pick ports the same way.
var FreePort = freePort

// freePort returns a free loopback port that the macOS wildcard probe also
// accepts. A port that is free on 127.0.0.1 can still be another user's source
// port elsewhere, which the probe rejects.
func freePort(t testing.TB) uint16 {
	t.Helper()
	for {
		listener, err := net.Listen("tcp4", "127.0.0.1:0")
		if err != nil {
			t.Fatal(err)
		}
		port := uint16(listener.Addr().(*net.TCPAddr).Port)
		if err := listener.Close(); err != nil {
			t.Fatal(err)
		}
		if _, err := wildcardOwner(port); err == nil {
			return port
		}
	}
}
