// Package config loads and resolves Kamui's user configuration.
package config

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/narasaka/kamui/internal/mirror"
	"github.com/narasaka/kamui/internal/proxy"
	"github.com/narasaka/kamui/internal/session"
)

// Loader reads the optional configuration file at Path.
type Loader struct {
	Path string
}

// Overrides contains explicitly supplied command-line values. A nil pointer
// or slice means the corresponding flag was not supplied.
type Overrides struct {
	Browser           *string
	Loopback          *string
	OpenBrowserOnSSH  *bool
	IdleTimeout       *time.Duration
	StopBrowserOnStop *bool
	IncludePorts      []string
	ExcludePorts      []string
}

// Effective is the fully resolved configuration for one destination.
type Effective struct {
	Browser           string
	LoopbackMode      proxy.LoopbackMode
	OpenBrowserOnSSH  bool
	IdleTimeout       time.Duration
	StopBrowserOnStop bool
	PortPolicy        mirror.PortPolicy
}

// The omit tags only shape files that SaveExcludedPorts writes; reading
// treats an omitted value and an empty one alike.
type fileConfig struct {
	DefaultBrowser    string                `json:"defaultBrowser,omitempty"`
	BrowserLoopback   string                `json:"browserLoopback,omitempty"`
	Loopback          string                `json:"loopback,omitempty"`
	OpenBrowserOnSSH  *bool                 `json:"openBrowserOnSSH,omitempty"`
	IdleTimeout       string                `json:"idleTimeout,omitempty"`
	StopBrowserOnStop *bool                 `json:"stopBrowserOnStop,omitempty"`
	Ports             portConfig            `json:"ports,omitzero"`
	Hosts             map[string]hostConfig `json:"hosts,omitempty"`
}

type hostConfig struct {
	Browser           string     `json:"browser,omitempty"`
	BrowserLoopback   string     `json:"browserLoopback,omitempty"`
	Loopback          string     `json:"loopback,omitempty"`
	OpenBrowserOnSSH  *bool      `json:"openBrowserOnSSH,omitempty"`
	IdleTimeout       string     `json:"idleTimeout,omitempty"`
	StopBrowserOnStop *bool      `json:"stopBrowserOnStop,omitempty"`
	Ports             portConfig `json:"ports,omitzero"`
}

type portConfig struct {
	Include []string `json:"include,omitempty"`
	Exclude []string `json:"exclude,omitempty"`
}

// Resolve applies CLI, host, global, then built-in precedence.
func (l Loader) Resolve(ctx context.Context, destination session.Destination, overrides Overrides) (Effective, error) {
	if err := ctx.Err(); err != nil {
		return Effective{}, err
	}

	file, err := l.read()
	if err != nil {
		return Effective{}, err
	}

	effective := Effective{
		Browser: file.DefaultBrowser,
	}
	var hostPorts portConfig
	globalLoopback, err := configuredBrowserLoopback(file.BrowserLoopback, file.Loopback, "global configuration")
	if err != nil {
		return Effective{}, err
	}
	if globalLoopback != "" {
		effective.LoopbackMode, err = proxy.ParseLoopbackMode(globalLoopback)
		if err != nil {
			return Effective{}, fmt.Errorf("parse global browserLoopback: %w", err)
		}
	}
	if file.OpenBrowserOnSSH != nil {
		effective.OpenBrowserOnSSH = *file.OpenBrowserOnSSH
	}
	if file.StopBrowserOnStop != nil {
		effective.StopBrowserOnStop = *file.StopBrowserOnStop
	}
	if file.IdleTimeout != "" {
		effective.IdleTimeout, err = time.ParseDuration(file.IdleTimeout)
		if err != nil {
			return Effective{}, fmt.Errorf("parse global idleTimeout: %w", err)
		}
		if effective.IdleTimeout < 0 {
			return Effective{}, fmt.Errorf("global idleTimeout must not be negative")
		}
	}

	if host, ok := file.Hosts[destination.String()]; ok {
		hostPorts = host.Ports
		if host.Browser != "" {
			effective.Browser = host.Browser
		}
		hostLoopback, loopbackErr := configuredBrowserLoopback(host.BrowserLoopback, host.Loopback, "host "+destination.String())
		if loopbackErr != nil {
			return Effective{}, loopbackErr
		}
		if hostLoopback != "" {
			effective.LoopbackMode, err = proxy.ParseLoopbackMode(hostLoopback)
			if err != nil {
				return Effective{}, fmt.Errorf("parse browserLoopback for %s: %w", destination, err)
			}
		}
		if host.OpenBrowserOnSSH != nil {
			effective.OpenBrowserOnSSH = *host.OpenBrowserOnSSH
		}
		if host.StopBrowserOnStop != nil {
			effective.StopBrowserOnStop = *host.StopBrowserOnStop
		}
		if host.IdleTimeout != "" {
			effective.IdleTimeout, err = time.ParseDuration(host.IdleTimeout)
			if err != nil {
				return Effective{}, fmt.Errorf("parse idleTimeout for %s: %w", destination, err)
			}
			if effective.IdleTimeout < 0 {
				return Effective{}, fmt.Errorf("idleTimeout for %s must not be negative", destination)
			}
		}
	}

	if overrides.Browser != nil {
		effective.Browser = *overrides.Browser
	}
	if overrides.Loopback != nil {
		effective.LoopbackMode, err = proxy.ParseLoopbackMode(*overrides.Loopback)
		if err != nil {
			return Effective{}, fmt.Errorf("parse loopback override: %w", err)
		}
	}
	if overrides.OpenBrowserOnSSH != nil {
		effective.OpenBrowserOnSSH = *overrides.OpenBrowserOnSSH
	}
	if overrides.IdleTimeout != nil {
		if *overrides.IdleTimeout < 0 {
			return Effective{}, fmt.Errorf("idleTimeout override must not be negative")
		}
		effective.IdleTimeout = *overrides.IdleTimeout
	}
	if overrides.StopBrowserOnStop != nil {
		effective.StopBrowserOnStop = *overrides.StopBrowserOnStop
	}
	effective.PortPolicy, err = resolvePortPolicy(file.Ports, hostPorts, overrides)
	if err != nil {
		return Effective{}, err
	}

	return effective, nil
}

func (l Loader) read() (fileConfig, error) {
	var file fileConfig
	contents, err := os.ReadFile(l.Path)
	if os.IsNotExist(err) {
		return file, nil
	}
	if err != nil {
		return file, fmt.Errorf("read configuration: %w", err)
	}
	decoder := json.NewDecoder(bytes.NewReader(contents))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&file); err != nil {
		return file, fmt.Errorf("decode configuration: %w", err)
	}
	if err := decoder.Decode(&struct{}{}); err != io.EOF {
		if err == nil {
			err = fmt.Errorf("multiple JSON values")
		}
		return file, fmt.Errorf("decode configuration: trailing content: %w", err)
	}
	return file, nil
}

// ParsePortRanges parses port-policy values: each one TCP port or an
// inclusive range.
func ParsePortRanges(specs []string) ([]mirror.PortRange, error) {
	ranges := make([]mirror.PortRange, 0, len(specs))
	for _, spec := range specs {
		portRange, err := parsePortRange(spec)
		if err != nil {
			return nil, err
		}
		ranges = append(ranges, portRange)
	}
	return ranges, nil
}

// SaveExcludedPorts adds ranges to the exact destination's ports.exclude
// list, so every later session to it skips them, and reports whether the file
// changed. It refuses, without writing, when the host's own include list
// would keep one mirrored. The file is rewritten whole, with every setting it
// had, under a lock so that concurrent saves don't lose each other's ports.
func (l Loader) SaveExcludedPorts(destination session.Destination, ranges []mirror.PortRange) (bool, error) {
	unlock, err := lockFile(l.Path + ".lock")
	if err != nil {
		return false, err
	}
	defer unlock()
	file, err := l.read()
	if err != nil {
		return false, err
	}
	if file.Hosts == nil {
		file.Hosts = make(map[string]hostConfig)
	}
	host := file.Hosts[destination.String()]
	before, err := resolvePortPolicy(file.Ports, host.Ports, Overrides{})
	if err != nil {
		return false, err
	}
	changed := false
	for _, portRange := range ranges {
		spec := formatPortRange(portRange)
		if !excludesRange(before, portRange) && !slices.Contains(host.Ports.Exclude, spec) {
			host.Ports.Exclude = append(host.Ports.Exclude, spec)
			changed = true
		}
	}
	after, err := resolvePortPolicy(file.Ports, host.Ports, Overrides{})
	if err != nil {
		return false, err
	}
	for _, portRange := range ranges {
		for port := int(portRange.Start); port <= int(portRange.End); port++ {
			if !after.Excludes(uint16(port)) {
				return false, fmt.Errorf("hosts[%q].ports.include in %s keeps port %d mirrored; remove it there to stop the port in every session", destination.String(), l.Path, port)
			}
		}
	}
	if !changed {
		return false, nil
	}
	file.Hosts[destination.String()] = host
	contents, err := json.MarshalIndent(file, "", "  ")
	if err != nil {
		return false, fmt.Errorf("encode configuration: %w", err)
	}
	if err := writeFile(l.Path, append(contents, '\n')); err != nil {
		return false, err
	}
	return true, nil
}

// lockFile holds an exclusive advisory lock on path, creating it and its
// directory, until the returned function runs.
func lockFile(path string) (func(), error) {
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return nil, fmt.Errorf("create configuration directory: %w", err)
	}
	file, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, fmt.Errorf("lock configuration: %w", err)
	}
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX); err != nil {
		_ = file.Close()
		return nil, fmt.Errorf("lock configuration: %w", err)
	}
	return func() {
		_ = syscall.Flock(int(file.Fd()), syscall.LOCK_UN)
		_ = file.Close()
	}, nil
}

func excludesRange(policy mirror.PortPolicy, portRange mirror.PortRange) bool {
	for port := int(portRange.Start); port <= int(portRange.End); port++ {
		if !policy.Excludes(uint16(port)) {
			return false
		}
	}
	return true
}

func formatPortRange(portRange mirror.PortRange) string {
	if portRange.Start == portRange.End {
		return strconv.Itoa(int(portRange.Start))
	}
	return fmt.Sprintf("%d-%d", portRange.Start, portRange.End)
}

// linkTarget follows symbolic links from path to the file they name, which
// need not exist yet. A link's relative target is taken from the link's real
// directory, so ".." climbs out of that directory and not out of the
// directory it was reached through.
func linkTarget(path string) (string, error) {
	for range 40 {
		resolved, err := filepath.EvalSymlinks(path)
		if err == nil {
			return resolved, nil
		}
		if !os.IsNotExist(err) {
			return "", err
		}
		info, err := os.Lstat(path)
		if os.IsNotExist(err) || (err == nil && info.Mode()&os.ModeSymlink == 0) {
			return path, nil
		}
		if err != nil {
			return "", err
		}
		target, err := os.Readlink(path)
		if err != nil {
			return "", err
		}
		if !filepath.IsAbs(target) {
			directory, err := filepath.EvalSymlinks(filepath.Dir(path))
			if err != nil {
				return "", err
			}
			target = directory + string(filepath.Separator) + target
		}
		// Resolve the target's directory through its links before
		// cleaning it, so "alias/.." leaves the directory alias names.
		if i := strings.LastIndex(target, string(filepath.Separator)); i > 0 {
			if directory, err := filepath.EvalSymlinks(target[:i]); err == nil {
				target = filepath.Join(directory, target[i+1:])
			}
		}
		path = target
	}
	return "", fmt.Errorf("too many symbolic links at %s", path)
}

// writeFile replaces path atomically, keeping its permissions. A symbolic
// link, such as one into a dotfiles repository, keeps pointing at the file
// it names, which is the one replaced.
func writeFile(path string, contents []byte) error {
	path, err := linkTarget(path)
	if err != nil {
		return fmt.Errorf("resolve configuration path: %w", err)
	}
	mode := os.FileMode(0o600)
	if info, err := os.Stat(path); err == nil {
		mode = info.Mode().Perm()
	}
	directory := filepath.Dir(path)
	if err := os.MkdirAll(directory, 0o700); err != nil {
		return fmt.Errorf("create configuration directory: %w", err)
	}
	temporary, err := os.CreateTemp(directory, ".config-*.json")
	if err != nil {
		return fmt.Errorf("write configuration: %w", err)
	}
	defer func() { _ = os.Remove(temporary.Name()) }()
	if err := temporary.Chmod(mode); err != nil {
		_ = temporary.Close()
		return fmt.Errorf("write configuration: %w", err)
	}
	if _, err := temporary.Write(contents); err != nil {
		_ = temporary.Close()
		return fmt.Errorf("write configuration: %w", err)
	}
	if err := temporary.Close(); err != nil {
		return fmt.Errorf("write configuration: %w", err)
	}
	if err := os.Rename(temporary.Name(), path); err != nil {
		return fmt.Errorf("write configuration: %w", err)
	}
	return nil
}

func resolvePortPolicy(global, host portConfig, overrides Overrides) (mirror.PortPolicy, error) {
	excluded := make([]bool, 1<<16)
	defaultPolicy := mirror.DefaultPortPolicy()
	for port := 1; port < len(excluded); port++ {
		excluded[port] = defaultPolicy.Excludes(uint16(port))
	}
	for _, rules := range []struct {
		location string
		ports    portConfig
	}{
		{location: "global ports", ports: global},
		{location: "host ports", ports: host},
		{location: "command-line ports", ports: portConfig{Include: overrides.IncludePorts, Exclude: overrides.ExcludePorts}},
	} {
		if err := applyPortRules(excluded, rules.ports, rules.location); err != nil {
			return mirror.PortPolicy{}, err
		}
	}
	return mirror.NewPortPolicy(excludedPortRanges(excluded)), nil
}

func applyPortRules(excluded []bool, configured portConfig, location string) error {
	for _, spec := range configured.Exclude {
		portRange, err := parsePortRange(spec)
		if err != nil {
			return fmt.Errorf("parse %s.exclude: %w", location, err)
		}
		for port := int(portRange.Start); port <= int(portRange.End); port++ {
			excluded[port] = true
		}
	}
	for _, spec := range configured.Include {
		portRange, err := parsePortRange(spec)
		if err != nil {
			return fmt.Errorf("parse %s.include: %w", location, err)
		}
		for port := int(portRange.Start); port <= int(portRange.End); port++ {
			excluded[port] = false
		}
	}
	return nil
}

func parsePortRange(spec string) (mirror.PortRange, error) {
	value := strings.TrimSpace(spec)
	startText, endText, hasRange := strings.Cut(value, "-")
	if !hasRange {
		endText = startText
	}
	if startText == "" || endText == "" || strings.Contains(endText, "-") {
		return mirror.PortRange{}, fmt.Errorf("invalid port or range %q", spec)
	}
	parsePort := func(text string) (uint16, error) {
		value, err := strconv.ParseUint(strings.TrimSpace(text), 10, 16)
		if err != nil || value == 0 {
			return 0, fmt.Errorf("invalid TCP port %q", strings.TrimSpace(text))
		}
		return uint16(value), nil
	}
	start, err := parsePort(startText)
	if err != nil {
		return mirror.PortRange{}, err
	}
	end, err := parsePort(endText)
	if err != nil {
		return mirror.PortRange{}, err
	}
	if start > end {
		return mirror.PortRange{}, fmt.Errorf("port range %q starts after it ends", spec)
	}
	return mirror.PortRange{Start: start, End: end}, nil
}

func excludedPortRanges(excluded []bool) []mirror.PortRange {
	var ranges []mirror.PortRange
	for start := 1; start < len(excluded); {
		if !excluded[start] {
			start++
			continue
		}
		end := start
		for end+1 < len(excluded) && excluded[end+1] {
			end++
		}
		ranges = append(ranges, mirror.PortRange{Start: uint16(start), End: uint16(end)})
		start = end + 1
	}
	return ranges
}

func configuredBrowserLoopback(current, legacy, location string) (string, error) {
	if current != "" && legacy != "" {
		return "", fmt.Errorf("%s sets both browserLoopback and deprecated loopback", location)
	}
	if current != "" {
		return current, nil
	}
	return legacy, nil
}
