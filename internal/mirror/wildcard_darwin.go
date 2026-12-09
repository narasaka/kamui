package mirror

import (
	"errors"
	"os"
	"syscall"
)

// wildcardOwner reports which wildcard address, if any, another socket
// already holds for port. macOS lets a loopback bind succeed beside a wildcard
// listener and then routes loopback traffic to the more specific loopback
// socket, so binding loopback there would silently take traffic from a local
// service. Each probe binds without listening and closes at once, so it never
// accepts a connection. Errors other than address-in-use are left to the
// loopback binds. The probe can't tell a listener from a bound-only socket, or
// from another user's socket on the port, so those also read as owners.
func wildcardOwner(port uint16) (string, error) {
	if err := probeBind(syscall.AF_INET, &syscall.SockaddrInet4{Port: int(port)}); errors.Is(err, syscall.EADDRINUSE) {
		return "0.0.0.0", err
	}
	if err := probeBind(syscall.AF_INET6, &syscall.SockaddrInet6{Port: int(port)}); errors.Is(err, syscall.EADDRINUSE) {
		return "::", err
	}
	return "", nil
}

func probeBind(family int, address syscall.Sockaddr) error {
	syscall.ForkLock.RLock()
	fd, err := syscall.Socket(family, syscall.SOCK_STREAM, 0)
	if err == nil {
		syscall.CloseOnExec(fd)
	}
	syscall.ForkLock.RUnlock()
	if err != nil {
		return os.NewSyscallError("socket", err)
	}
	defer func() { _ = syscall.Close(fd) }()
	// Match Go's own listeners so lingering TIME_WAIT connections on the port
	// don't read as an owner.
	if err := syscall.SetsockoptInt(fd, syscall.SOL_SOCKET, syscall.SO_REUSEADDR, 1); err != nil {
		return os.NewSyscallError("setsockopt", err)
	}
	if family == syscall.AF_INET6 {
		// IPv4 is probed separately; a dual-stack listener already fails that probe.
		if err := syscall.SetsockoptInt(fd, syscall.IPPROTO_IPV6, syscall.IPV6_V6ONLY, 1); err != nil {
			return os.NewSyscallError("setsockopt", err)
		}
	}
	return os.NewSyscallError("bind", syscall.Bind(fd, address))
}
