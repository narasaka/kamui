package config_test

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/narasaka/kamui/internal/config"
	"github.com/narasaka/kamui/internal/mirror"
	"github.com/narasaka/kamui/internal/proxy"
	"github.com/narasaka/kamui/internal/session"
)

func TestLoaderResolvesCLIHostGlobalAndDefaultPrecedence(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	contents := `{
  "defaultBrowser": "chrome",
  "openBrowserOnSSH": true,
  "hosts": {
    "reyna": {
      "browser": "firefox",
      "idleTimeout": "30m"
    }
  }
}`
	if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
	destination, err := session.ParseDestination("reyna")
	if err != nil {
		t.Fatal(err)
	}
	overrideBrowser := "arc"
	overrideOpen := false

	got, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{
		Browser:          &overrideBrowser,
		OpenBrowserOnSSH: &overrideOpen,
	})
	if err != nil {
		t.Fatalf("Resolve returned error: %v", err)
	}
	if got.Browser != "arc" {
		t.Errorf("Browser = %q, want CLI override %q", got.Browser, "arc")
	}
	if got.OpenBrowserOnSSH {
		t.Error("OpenBrowserOnSSH = true, want CLI override false")
	}
	if got.IdleTimeout != 30*time.Minute {
		t.Errorf("IdleTimeout = %v, want host value %v", got.IdleTimeout, 30*time.Minute)
	}
	if got.StopBrowserOnStop {
		t.Error("StopBrowserOnStop = true, want built-in default false")
	}
}

func TestLoaderDefaultsToExcludingSystemPorts(t *testing.T) {
	t.Parallel()

	destination, err := session.ParseDestination("reyna")
	if err != nil {
		t.Fatal(err)
	}
	effective, err := (config.Loader{Path: filepath.Join(t.TempDir(), "missing.json")}).Resolve(
		context.Background(), destination, config.Overrides{},
	)
	if err != nil {
		t.Fatal(err)
	}
	for _, port := range []uint16{1, 22, 80, 443, 1023} {
		if !effective.PortPolicy.Excludes(port) {
			t.Errorf("port %d is included, want excluded", port)
		}
	}
	for _, port := range []uint16{1024, 3000, 65535} {
		if effective.PortPolicy.Excludes(port) {
			t.Errorf("port %d is excluded, want included", port)
		}
	}
}

func TestLoaderResolvesPortRulesByScope(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	contents := `{
  "ports": {
    "exclude": ["5432-5433"],
    "include": ["80"]
  },
  "hosts": {
    "reyna": {
      "ports": {
        "exclude": ["80", "3000-3001"],
        "include": ["443-444"]
      }
    }
  }
}`
	if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
	destination, _ := session.ParseDestination("reyna")

	effective, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{
		IncludePorts: []string{"3000-3001", "4001"},
		ExcludePorts: []string{"4000-4001"},
	})
	if err != nil {
		t.Fatal(err)
	}
	wantExcluded := map[uint16]bool{
		22: true, 80: true, 443: false, 444: false, 1024: false, 3000: false, 3001: false,
		4000: true, 4001: false, 5432: true, 5433: true,
	}
	for port, want := range wantExcluded {
		if got := effective.PortPolicy.Excludes(port); got != want {
			t.Errorf("port %d excluded = %t, want %t", port, got, want)
		}
	}
}

func TestLoaderRejectsInvalidPortRules(t *testing.T) {
	t.Parallel()

	destination, _ := session.ParseDestination("reyna")
	for name, contents := range map[string]string{
		"zero":                 `{"ports":{"exclude":["0"]}}`,
		"above TCP range":      `{"ports":{"exclude":["65536"]}}`,
		"reversed range":       `{"ports":{"exclude":["443-80"]}}`,
		"multiple separators":  `{"ports":{"exclude":["80-81-82"]}}`,
		"non-numeric":          `{"ports":{"include":["https"]}}`,
		"numeric JSON value":   `{"ports":{"include":[443]}}`,
		"unknown nested field": `{"ports":{"ignored":["22"]}}`,
	} {
		name, contents := name, contents
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			path := filepath.Join(t.TempDir(), "config.json")
			if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
				t.Fatal(err)
			}
			if _, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{}); err == nil {
				t.Fatalf("Resolve accepted %s", contents)
			}
		})
	}
}

func TestLoaderRejectsUnknownConfigurationFields(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	if err := os.WriteFile(path, []byte(`{"defaultBrowzer":"firefox"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	destination, err := session.ParseDestination("reyna")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{}); err == nil {
		t.Fatal("Resolve succeeded with an unknown field, want an error")
	}
}

func TestLoaderResolvesGlobalLoopbackMode(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	if err := os.WriteFile(path, []byte(`{"browserLoopback":"local-first"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	destination, _ := session.ParseDestination("reyna")

	effective, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{})
	if err != nil {
		t.Fatal(err)
	}
	if effective.LoopbackMode != proxy.LocalFirst {
		t.Fatalf("LoopbackMode = %v, want local-first", effective.LoopbackMode)
	}
}

func TestLoaderResolvesHostLoopbackModeOverGlobal(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	contents := `{"loopback":"local-first","hosts":{"reyna":{"loopback":"remote-only"}}}`
	if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
	destination, _ := session.ParseDestination("reyna")

	effective, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{})
	if err != nil {
		t.Fatal(err)
	}
	if effective.LoopbackMode != proxy.RemoteOnly {
		t.Fatalf("LoopbackMode = %v, want host remote-only", effective.LoopbackMode)
	}
}

func TestLoaderResolvesLoopbackOverrideOverHost(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	contents := `{"hosts":{"reyna":{"loopback":"remote-only"}}}`
	if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
		t.Fatal(err)
	}
	destination, _ := session.ParseDestination("reyna")
	override := "local-first"

	effective, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{Loopback: &override})
	if err != nil {
		t.Fatal(err)
	}
	if effective.LoopbackMode != proxy.LocalFirst {
		t.Fatalf("LoopbackMode = %v, want CLI local-first", effective.LoopbackMode)
	}
}

func TestLoaderRejectsTrailingJSONAndNegativeIdleTimeouts(t *testing.T) {
	t.Parallel()

	destination, _ := session.ParseDestination("reyna")
	for name, contents := range map[string]string{
		"trailing document":       `{} {}`,
		"negative global timeout": `{"idleTimeout":"-1s"}`,
		"negative host timeout":   `{"hosts":{"reyna":{"idleTimeout":"-1s"}}}`,
		"invalid global loopback": `{"loopback":"sometimes-local"}`,
		"invalid host loopback":   `{"hosts":{"reyna":{"loopback":"sometimes-local"}}}`,
		"both global spellings":   `{"browserLoopback":"remote-only","loopback":"local-first"}`,
		"both host spellings":     `{"hosts":{"reyna":{"browserLoopback":"remote-only","loopback":"local-first"}}}`,
	} {
		name, contents := name, contents
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			path := filepath.Join(t.TempDir(), "config.json")
			if err := os.WriteFile(path, []byte(contents), 0o600); err != nil {
				t.Fatal(err)
			}
			if _, err := (config.Loader{Path: path}).Resolve(context.Background(), destination, config.Overrides{}); err == nil {
				t.Fatalf("Resolve accepted %s", contents)
			}
		})
	}
}

func TestSaveExcludedPortsKeepsOtherSettings(t *testing.T) {
	t.Parallel()

	directory := t.TempDir()
	path := filepath.Join(directory, "config.json")
	original := `{
  "defaultBrowser": "arc",
  "ports": {"exclude": ["5432"]},
  "hosts": {
    "reyna": {"idleTimeout": "30m", "ports": {"include": ["443"]}},
    "pi": {"browser": "firefox"}
  }
}`
	if err := os.WriteFile(path, []byte(original), 0o640); err != nil {
		t.Fatal(err)
	}
	loader := config.Loader{Path: path}
	reyna, _ := session.ParseDestination("reyna")
	if changed, err := loader.SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}, {Start: 8000, End: 8099}}); err != nil || !changed {
		t.Fatalf("SaveExcludedPorts = %v, %v; want a change", changed, err)
	}
	contents, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	want := `{
  "defaultBrowser": "arc",
  "ports": {
    "exclude": [
      "5432"
    ]
  },
  "hosts": {
    "pi": {
      "browser": "firefox"
    },
    "reyna": {
      "idleTimeout": "30m",
      "ports": {
        "include": [
          "443"
        ],
        "exclude": [
          "3000",
          "8000-8099"
        ]
      }
    }
  }
}
`
	if string(contents) != want {
		t.Fatalf("saved configuration =\n%s\nwant\n%s", contents, want)
	}
	if info, err := os.Stat(path); err != nil || info.Mode().Perm() != 0o640 {
		t.Fatalf("mode = %v, %v; want 0640 kept", info.Mode().Perm(), err)
	}
	effective, err := loader.Resolve(context.Background(), reyna, config.Overrides{})
	if err != nil {
		t.Fatal(err)
	}
	if !effective.PortPolicy.Excludes(3000) || !effective.PortPolicy.Excludes(8050) || effective.PortPolicy.Excludes(443) || effective.IdleTimeout != 30*time.Minute {
		t.Fatalf("effective configuration after saving = %#v", effective)
	}

	// Ports that are already excluded leave the file as it is.
	if err := os.WriteFile(path, []byte(original), 0o640); err != nil {
		t.Fatal(err)
	}
	if changed, err := loader.SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 5432, End: 5432}, {Start: 22, End: 22}}); err != nil || changed {
		t.Fatalf("SaveExcludedPorts = %v, %v; want no change", changed, err)
	}
	if contents, _ := os.ReadFile(path); string(contents) != original {
		t.Fatalf("already excluded ports rewrote the file:\n%s", contents)
	}
}

func TestSaveExcludedPortsCreatesFileAndFollowsSymlink(t *testing.T) {
	t.Parallel()

	directory := t.TempDir()
	reyna, _ := session.ParseDestination("reyna")
	created := filepath.Join(directory, "kamui", "config.json")
	if _, err := (config.Loader{Path: created}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}}); err != nil {
		t.Fatal(err)
	}
	contents, err := os.ReadFile(created)
	if err != nil {
		t.Fatal(err)
	}
	if want := "{\n  \"hosts\": {\n    \"reyna\": {\n      \"ports\": {\n        \"exclude\": [\n          \"3000\"\n        ]\n      }\n    }\n  }\n}\n"; string(contents) != want {
		t.Fatalf("created configuration = %q, want %q", contents, want)
	}
	if info, _ := os.Stat(created); info.Mode().Perm() != 0o600 {
		t.Fatalf("created mode = %v, want 0600", info.Mode().Perm())
	}

	target := filepath.Join(directory, "dotfiles.json")
	if err := os.WriteFile(target, []byte(`{}`), 0o600); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(directory, "linked.json")
	if err := os.Symlink(target, link); err != nil {
		t.Fatal(err)
	}
	if _, err := (config.Loader{Path: link}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}}); err != nil {
		t.Fatal(err)
	}
	if info, err := os.Lstat(link); err != nil || info.Mode()&os.ModeSymlink == 0 {
		t.Fatalf("configuration link was replaced: %v, %v", info, err)
	}
	if contents, _ := os.ReadFile(target); !strings.Contains(string(contents), `"3000"`) {
		t.Fatalf("link target = %s, want the saved port", contents)
	}

	// A link whose target doesn't exist yet keeps pointing at it.
	dangling := filepath.Join(directory, "dangling.json")
	missing := filepath.Join(directory, "dotfiles", "kamui.json")
	if err := os.Symlink(missing, dangling); err != nil {
		t.Fatal(err)
	}
	if _, err := (config.Loader{Path: dangling}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}}); err != nil {
		t.Fatal(err)
	}
	if info, err := os.Lstat(dangling); err != nil || info.Mode()&os.ModeSymlink == 0 {
		t.Fatalf("dangling configuration link was replaced: %v, %v", info, err)
	}
	if contents, _ := os.ReadFile(missing); !strings.Contains(string(contents), `"3000"`) {
		t.Fatalf("dangling link target = %s, want the saved port", contents)
	}
	// A relative link climbs out of its real directory, even when that
	// directory is reached through another link.
	real := filepath.Join(directory, "dotfiles", "deep", "kamui")
	if err := os.MkdirAll(real, 0o700); err != nil {
		t.Fatal(err)
	}
	linkedDirectory := filepath.Join(directory, "home", "kamui")
	if err := os.MkdirAll(filepath.Dir(linkedDirectory), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(real, linkedDirectory); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join("..", "shared.json"), filepath.Join(real, "config.json")); err != nil {
		t.Fatal(err)
	}
	shared := filepath.Join(directory, "dotfiles", "deep", "shared.json")
	for _, contents := range []string{"", "{}"} {
		_ = os.Remove(shared)
		if contents != "" {
			if err := os.WriteFile(shared, []byte(contents), 0o600); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := (config.Loader{Path: filepath.Join(linkedDirectory, "config.json")}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}}); err != nil {
			t.Fatal(err)
		}
		if got, _ := os.ReadFile(shared); !strings.Contains(string(got), `"3000"`) {
			t.Fatalf("with target %q present: shared.json = %s, want the saved port", contents, got)
		}
		if _, err := os.Stat(filepath.Join(directory, "home", "shared.json")); !os.IsNotExist(err) {
			t.Fatalf("save went through the link's spelled path: %v", err)
		}
	}

	// A missing target whose own path climbs out of a linked directory
	// lands where the kernel would create it.
	climbing := filepath.Join(directory, "climb")
	if err := os.MkdirAll(climbing, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(real, filepath.Join(climbing, "alias")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("alias/../saved.json", filepath.Join(climbing, "config.json")); err != nil {
		t.Fatal(err)
	}
	if _, err := (config.Loader{Path: filepath.Join(climbing, "config.json")}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}}); err != nil {
		t.Fatal(err)
	}
	if got, _ := os.ReadFile(filepath.Join(filepath.Dir(real), "saved.json")); !strings.Contains(string(got), `"3000"`) {
		t.Fatalf("alias/../saved.json = %s, want the saved port beside the alias's target", got)
	}
	if _, err := os.Stat(filepath.Join(climbing, "saved.json")); !os.IsNotExist(err) {
		t.Fatalf("save cleaned alias/.. away: %v", err)
	}
}

func TestConcurrentSavesKeepEveryPort(t *testing.T) {
	t.Parallel()

	loader := config.Loader{Path: filepath.Join(t.TempDir(), "config.json")}
	reyna, _ := session.ParseDestination("reyna")
	var wg sync.WaitGroup
	errs := make(chan error, 32)
	for port := uint16(3000); port < 3032; port++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			_, err := loader.SaveExcludedPorts(reyna, []mirror.PortRange{{Start: port, End: port}})
			errs <- err
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		if err != nil {
			t.Fatal(err)
		}
	}
	effective, err := loader.Resolve(context.Background(), reyna, config.Overrides{})
	if err != nil {
		t.Fatal(err)
	}
	for port := uint16(3000); port < 3032; port++ {
		if !effective.PortPolicy.Excludes(port) {
			t.Fatalf("port %d was lost from concurrent saves", port)
		}
	}
}

func TestSaveExcludedPortsRefusesPortHostIncludeKeeps(t *testing.T) {
	t.Parallel()

	path := filepath.Join(t.TempDir(), "config.json")
	original := `{"hosts":{"reyna":{"ports":{"include":["3000-3999"]}}}}`
	if err := os.WriteFile(path, []byte(original), 0o600); err != nil {
		t.Fatal(err)
	}
	reyna, _ := session.ParseDestination("reyna")
	_, err := (config.Loader{Path: path}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}})
	if err == nil || !strings.Contains(err.Error(), `hosts["reyna"].ports.include`) || !strings.Contains(err.Error(), "port 3000") {
		t.Fatalf("error = %v, want the host include rule named", err)
	}
	if contents, _ := os.ReadFile(path); string(contents) != original {
		t.Fatalf("refused save changed the file: %s", contents)
	}

	if err := os.WriteFile(path, []byte(`{"unknown": true}`), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := (config.Loader{Path: path}).SaveExcludedPorts(reyna, []mirror.PortRange{{Start: 3000, End: 3000}}); err == nil {
		t.Fatal("saving into an invalid configuration succeeded")
	}
}
