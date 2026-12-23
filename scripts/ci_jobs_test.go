package scripts_test

import (
	"bytes"
	"encoding/json"
	"io"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
)

var allCIGroups = []string{"go", "macos-app", "linux-app", "browser-smoke", "site"}

// Every group that builds or tests Kamui's code, but not the website.
var codeCIGroups = []string{"go", "macos-app", "linux-app", "browser-smoke"}

func TestCIJobsSelectsGroupsForChangedPaths(t *testing.T) {
	for _, test := range []struct {
		name  string
		paths []string
		want  []string
	}{
		{name: "nothing changed", want: []string{}},
		{name: "docs only", paths: []string{"docs/cli.md", "README.md", "assets/logo.svg"}, want: []string{"site"}},
		{name: "website", paths: []string{"site/src/pages/index.astro"}, want: []string{"site"}},
		{name: "unchecked files", paths: []string{"assets/logo.svg", ".gitignore"}, want: []string{}},
		{name: "CLI formula template", paths: []string{"Formula/kamui-cli.rb"}, want: []string{"go"}},
		{name: "Go change in the CLI bundled with the menu bar app", paths: []string{"internal/proxy/proxy.go"}, want: codeCIGroups},
		{name: "CLI contract used by the menu bar app", paths: []string{"internal/cliapp/status_json.go"}, want: codeCIGroups},
		{name: "status fixture read by the menu bar app tests", paths: []string{"internal/cliapp/testdata/status.json"}, want: codeCIGroups},
		{name: "desktop app source", paths: []string{"desktop/src/ui/model.rs"}, want: []string{"macos-app", "linux-app"}},
		{name: "menu bar app bundle resources checked by Go tests", paths: []string{"desktop/Resources/Info.plist"}, want: []string{"go", "macos-app", "linux-app"}},
		{name: "lint configuration", paths: []string{".golangci.yml"}, want: []string{"go"}},
		{name: "Go module", paths: []string{"go.mod"}, want: codeCIGroups},
		{name: "Go checksums", paths: []string{"go.sum"}, want: codeCIGroups},
		{name: "CLI entry point", paths: []string{"cmd/kamui/main.go"}, want: codeCIGroups},
		{name: "session status reported by status --json", paths: []string{"internal/session/session.go"}, want: codeCIGroups},
		{name: "non-interactive mirroring used by the menu bar app", paths: []string{"internal/app/app.go"}, want: codeCIGroups},
		{name: "integration tests", paths: []string{"integration/browser_test.go"}, want: []string{"go", "browser-smoke"}},
		{name: "Makefile", paths: []string{"Makefile"}, want: []string{"go", "macos-app", "linux-app"}},
		{name: "menu bar app build script", paths: []string{"scripts/build-macos-app.sh"}, want: []string{"go", "macos-app"}},
		{name: "Linux app build script", paths: []string{"scripts/build-linux-app.sh"}, want: []string{"go", "linux-app"}},
		{name: "Linux desktop entry", paths: []string{"packaging/linux/dev.narasaka.kamui.desktop"}, want: []string{"go", "linux-app"}},
		{name: "Arch recipe", paths: []string{"packaging/arch/PKGBUILD"}, want: []string{"go", "linux-app"}},
		{name: "files packaged with the Linux app", paths: []string{"assets/brand/icon-64.png", "LICENSE"}, want: []string{"linux-app"}},
		{name: "menu bar app cask", paths: []string{"Casks/kamui.rb"}, want: []string{"go", "macos-app"}},
		{name: "workflow", paths: []string{"docs/cli.md", ".github/workflows/ci.yml"}, want: allCIGroups},
		{name: "job selection script", paths: []string{"scripts/ci-jobs.sh"}, want: allCIGroups},
		{name: "path without a filter", paths: []string{"docs/cli.md", "tools/generate.sh"}, want: allCIGroups},
	} {
		t.Run(test.name, func(t *testing.T) {
			if got := runCIJobs(t, strings.Join(test.paths, "\n")); !slices.Equal(got, test.want) {
				t.Fatalf("ci-jobs.sh selected %q for %q, want %q", got, test.paths, test.want)
			}
		})
	}

	if got := runCIJobs(t, "", "--all"); !slices.Equal(got, allCIGroups) {
		t.Fatalf("ci-jobs.sh --all selected %q, want %q", got, allCIGroups)
	}
}

func TestCIJobsReadsEveryPathAfterSelectingAllGroups(t *testing.T) {
	command := exec.Command(filepath.Join(mustGetwd(t), "ci-jobs.sh"))
	stdin, err := command.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	var output bytes.Buffer
	command.Stdout = &output
	command.Stderr = &output
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	// More than a pipe buffer of paths after one that selects every group.
	paths := ".github/workflows/ci.yml\n" + strings.Repeat("docs/cli.md\n", 20000)
	_, writeErr := io.WriteString(stdin, paths)
	closeErr := stdin.Close()
	if err := command.Wait(); err != nil {
		t.Fatalf("ci-jobs.sh failed: %v\n%s", err, output.String())
	}
	if writeErr != nil || closeErr != nil {
		t.Fatalf("ci-jobs.sh stopped reading its input early: write %v, close %v", writeErr, closeErr)
	}
	if got := strings.TrimSpace(output.String()); got != `jobs=["go","macos-app","linux-app","browser-smoke","site"]` {
		t.Fatalf("ci-jobs.sh printed %q", got)
	}
}

func TestCIWorkflowSelectsJobsFromThePullRequestDiff(t *testing.T) {
	workflow := readRepositoryFile(t, ".github", "workflows", "ci.yml")
	for _, want := range []string{
		"          fetch-depth: 2\n",
		"            git diff --name-only --no-renames HEAD^1 HEAD | scripts/ci-jobs.sh\n",
		"            scripts/ci-jobs.sh --all\n",
		"    if: always()\n    needs: [changes,",
		"        if: always() && (contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled'))\n        run: exit 1\n",
	} {
		if !strings.Contains(workflow, want) {
			t.Fatalf("ci.yml no longer contains %q", strings.TrimSpace(want))
		}
	}
}

func TestCIWorkflowGatesEveryJobOnItsGroup(t *testing.T) {
	workflow := readRepositoryFile(t, ".github", "workflows", "ci.yml")
	_, jobsSection, found := strings.Cut(workflow, "\njobs:\n")
	if !found {
		t.Fatal("ci.yml has no jobs section")
	}
	header := regexp.MustCompile(`(?m)^  ([a-z0-9-]+):\n`)
	bounds := header.FindAllStringSubmatchIndex(jobsSection, -1)
	gate := regexp.MustCompile(`(?m)^    if: contains\(fromJSON\(needs\.changes\.outputs\.jobs\), '([a-z0-9-]+)'\)$`)

	var gated []string
	referenced := map[string]bool{}
	for index, bound := range bounds {
		job := jobsSection[bound[2]:bound[3]]
		end := len(jobsSection)
		if index+1 < len(bounds) {
			end = bounds[index+1][0]
		}
		body := jobsSection[bound[0]:end]
		switch job {
		case "changes":
			continue
		case "ci-passed":
			continue
		}
		match := gate.FindStringSubmatch(body)
		if match == nil || !strings.Contains(body, "\n    needs: changes\n") {
			t.Fatalf("CI job %s does not run only for its path group:\n%s", job, body)
		}
		if !slices.Contains(allCIGroups, match[1]) {
			t.Fatalf("CI job %s uses group %q, which scripts/ci-jobs.sh does not define", job, match[1])
		}
		referenced[match[1]] = true
		gated = append(gated, job)
	}
	for _, group := range allCIGroups {
		if !referenced[group] {
			t.Fatalf("no CI job runs for group %q", group)
		}
	}

	wantNeeds := "    needs: [changes, " + strings.Join(gated, ", ") + "]\n"
	if !strings.Contains(jobsSection, "  ci-passed:\n") || !strings.Contains(jobsSection, wantNeeds) {
		t.Fatalf("ci-passed job must use %q so one check covers every job", strings.TrimSpace(wantNeeds))
	}
}

func runCIJobs(t *testing.T, paths string, arguments ...string) []string {
	t.Helper()
	command := exec.Command(filepath.Join(mustGetwd(t), "ci-jobs.sh"), arguments...)
	command.Stdin = strings.NewReader(paths)
	output, err := command.CombinedOutput()
	if err != nil {
		t.Fatalf("ci-jobs.sh failed: %v\n%s", err, output)
	}
	value, found := strings.CutPrefix(strings.TrimSpace(string(output)), "jobs=")
	if !found {
		t.Fatalf("ci-jobs.sh printed %q, want a jobs= output", output)
	}
	var groups []string
	if err := json.Unmarshal([]byte(value), &groups); err != nil {
		t.Fatalf("ci-jobs.sh printed invalid JSON %q: %v", value, err)
	}
	return groups
}
