//go:build !darwin

package mirror

// wildcardOwner needs no probe outside macOS: Linux already refuses a loopback
// bind on a port that a wildcard listener holds, so the loopback bind reports
// the conflict itself.
func wildcardOwner(uint16) (string, error) {
	return "", nil
}
