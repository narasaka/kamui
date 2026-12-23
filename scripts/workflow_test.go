package scripts_test

import (
	"crypto/sha256"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
)

func TestBrowserCompatibilityWorkflowAvoidsRemovedHomebrewOptions(t *testing.T) {
	scriptsRoot, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	workflowPath := filepath.Join(filepath.Dir(scriptsRoot), ".github", "workflows", "browser-compatibility.yml")
	workflow, err := os.ReadFile(workflowPath)
	if err != nil {
		t.Fatal(err)
	}

	if strings.Contains(string(workflow), "--no-quarantine") {
		t.Fatal("browser compatibility workflow uses Homebrew's removed --no-quarantine option")
	}
}

// `brew install narasaka/tap/kamui` installs the menu bar app, so a release
// must not publish the tap without a signed app.
func TestReleaseWorkflowRequiresSignedMenuBarApp(t *testing.T) {
	workflow := readRepositoryFile(t, ".github", "workflows", "release.yml")
	var requirement string
	for _, step := range strings.Split(workflow, "\n      - ")[1:] {
		if strings.Contains(step, "if:") && !strings.HasPrefix(step, "name: Remove signing keychain") {
			t.Fatalf("release step is conditional, so a release can skip part of the tap:\n%s", step)
		}
		if strings.HasPrefix(step, "name: Require menu bar app signing credentials") {
			requirement = step
		}
	}
	if !strings.Contains(requirement, "exit 1") {
		t.Fatal("release workflow does not fail without the menu bar app signing secrets")
	}
	if !strings.Contains(releaseJob(t, "validate"), "name: Require menu bar app signing credentials") {
		t.Fatal("release workflow checks signing secrets only after the slow builds")
	}
	if !strings.Contains(workflow, "KAMUI_CODESIGN_IDENTITY: ${{ steps.keychain.outputs.identity }}") {
		t.Fatal("release workflow does not sign the menu bar app with the imported Developer ID identity")
	}
	if !strings.Contains(workflow, "scripts/update-homebrew-tap.rb homebrew-tap") {
		t.Fatal("release workflow does not write the tap with scripts/update-homebrew-tap.rb")
	}
}

// Only the job that publishes can write to the repository, and it publishes the
// Linux archives that the read-only jobs built, with their checksums.
func TestReleaseWorkflowPublishesChecksummedLinuxAppArchives(t *testing.T) {
	workflow := readRepositoryFile(t, ".github", "workflows", "release.yml")
	linux, release := releaseJob(t, "linux-app"), releaseJob(t, "release")

	if !strings.Contains(workflow, "\npermissions:\n  contents: read\n") ||
		strings.Count(workflow, "contents: write") != 1 ||
		!strings.Contains(release, "    permissions:\n      contents: write\n") {
		t.Error("contents: write is not limited to the release job")
	}
	if strings.Contains(linux, "secrets.") {
		t.Error("linux-app job can read release secrets")
	}
	for _, want := range []string{
		"    needs: validate\n",
		"- os: ubuntu-24.04\n            arch: amd64\n",
		"- os: ubuntu-24.04-arm\n            arch: arm64\n",
		"KAMUI_BUILD_COMMIT: ${{ needs.validate.outputs.commit }}",
		"KAMUI_BUILD_DATE: ${{ needs.validate.outputs.build_date }}",
		"path: dist/Kamui_${{ needs.validate.outputs.version }}_linux_${{ matrix.arch }}.tar.gz\n",
		"if-no-files-found: error\n",
	} {
		if !strings.Contains(linux, want) {
			t.Errorf("linux-app job lacks %q", want)
		}
	}
	toolchain := strings.Index(linux, "        working-directory: desktop\n        run: rustup toolchain install\n")
	if toolchain < 0 || toolchain > strings.Index(linux, "run: make check-linux-app") {
		t.Error("linux-app job does not install desktop/rust-toolchain.toml's toolchain before using it")
	}
	if !strings.Contains(release, "    needs: [validate, linux-app]\n") {
		t.Error("release job does not wait for the Linux archives")
	}
	packaged := strings.Index(release, "run: make package")
	added := strings.Index(release, "name: Add Linux desktop app archives and checksums")
	published := strings.Index(release, "gh release create")
	if packaged < 0 || added < packaged || published < added {
		t.Error("release job does not add the Linux archives and their checksums between packaging the CLI and publishing")
	}
}

// People download the CLI binaries alone and run `sha256sum -c checksums.txt`,
// which fails when that file names an archive they do not have.
func TestReleaseWorkflowKeepsLinuxAppChecksumsOutOfTheCLIChecksums(t *testing.T) {
	workspace, runnerTemp := t.TempDir(), t.TempDir()
	dist := filepath.Join(workspace, "dist")
	if err := os.Mkdir(dist, 0o755); err != nil {
		t.Fatal(err)
	}
	const cliChecksums = "0123 *kamui_1.2.3_linux_amd64\n"
	writeFile(t, filepath.Join(dist, "checksums.txt"), cliChecksums)
	writeFile(t, filepath.Join(dist, "linux-app-checksums.txt"), "4567 *Kamui_1.2.2_linux_amd64.tar.gz\n")
	var want string
	for _, arch := range []string{"amd64", "arm64"} {
		archive := "Kamui_1.2.3_linux_" + arch + ".tar.gz"
		directory := filepath.Join(runnerTemp, "linux-app", "linux-app-"+arch)
		if err := os.MkdirAll(directory, 0o755); err != nil {
			t.Fatal(err)
		}
		writeFile(t, filepath.Join(directory, archive), arch)
		want += fmt.Sprintf("%x *%s\n", sha256.Sum256([]byte(arch)), archive)
	}

	runReleaseStep(t, "Add Linux desktop app archives and checksums", workspace, "VERSION=1.2.3", "RUNNER_TEMP="+runnerTemp)
	if got := readFile(t, filepath.Join(dist, "checksums.txt")); got != cliChecksums {
		t.Errorf("checksums.txt changed to %q, want only the CLI binaries: %q", got, cliChecksums)
	}
	if got := readFile(t, filepath.Join(dist, "linux-app-checksums.txt")); got != want {
		t.Errorf("linux-app-checksums.txt holds %q, want %q", got, want)
	}
	for _, arch := range []string{"amd64", "arm64"} {
		if got := readFile(t, filepath.Join(dist, "Kamui_1.2.3_linux_"+arch+".tar.gz")); got != arch {
			t.Errorf("the %s archive holds %q after the step", arch, got)
		}
	}
}

func TestReleaseNotesStateLinuxAppRequirements(t *testing.T) {
	workspace, tools := t.TempDir(), t.TempDir()
	if err := os.Mkdir(filepath.Join(workspace, "dist"), 0o755); err != nil {
		t.Fatal(err)
	}
	writeFile(t, filepath.Join(workspace, "dist", "checksums.txt"), "")
	log := filepath.Join(workspace, "log")
	writeExecutable(t, filepath.Join(tools, "gh"), `#!/bin/sh
[ "$2" = view ] && exit 1
printf '%s\n' "$@" > "$GH_LOG"
`)
	notes := linuxAppNotes(t)
	for _, want := range []string{"glibc 2.39", "Ubuntu 24.04", "from source", "CLI binaries are unaffected"} {
		if !strings.Contains(notes, want) {
			t.Errorf("release notes %q lack %q", notes, want)
		}
	}

	runReleaseStep(t, "Publish GitHub release", workspace,
		"TAG=v1.2.3", "NOTES="+notes, "GH_LOG="+log, "PATH="+tools+":"+os.Getenv("PATH"))
	want := strings.Join([]string{
		"release", "create", "v1.2.3", "dist/checksums.txt", "--verify-tag",
		"--title", "Kamui v1.2.3", "--notes", notes, "--generate-notes",
	}, "\n") + "\n"
	if got := readFile(t, log); got != want {
		t.Errorf("gh was called with:\n%s\nwant:\n%s", got, want)
	}
}

// A maintainer can write the release before the workflow runs, and a failed
// workflow can run again.
func TestReleaseWorkflowAddsLinuxAppRequirementsToAnExistingRelease(t *testing.T) {
	notes := linuxAppNotes(t)
	const (
		written = "\n## \"Fixes\" & 'more'\r\n\n* `kamui` $(touch evaluated) `touch evaluated` $HOME ${TAG}\\n %s 100% .\n    code  \n\n.\n\n"
		view    = "release view v1.2.3\n"
		read    = "release view v1.2.3 --json body --jq .body + \".\"\n"
		edit    = "release edit v1.2.3 --notes-file -\n"
		upload  = "release upload v1.2.3 dist/checksums.txt --clobber\n"
	)
	for _, test := range []struct {
		name, body, fail, wantBody, wantCalls string
	}{
		{name: "without the notice", body: written, wantBody: notes + "\n\n" + written, wantCalls: view + read + edit + upload},
		{name: "without notes", wantBody: notes + "\n\n", wantCalls: view + read + edit + upload},
		{name: "with the notice", body: written + notes + written, wantBody: written + notes + written, wantCalls: view + read + upload},
		{name: "unreadable notes", body: written, fail: "read", wantBody: written, wantCalls: view + read},
		{name: "failed edit", body: written, fail: "edit", wantBody: written, wantCalls: view + read + edit},
	} {
		t.Run(test.name, func(t *testing.T) {
			workspace, tools, state := t.TempDir(), t.TempDir(), t.TempDir()
			if err := os.Mkdir(filepath.Join(workspace, "dist"), 0o755); err != nil {
				t.Fatal(err)
			}
			writeFile(t, filepath.Join(workspace, "dist", "checksums.txt"), "")
			log, body := filepath.Join(state, "log"), filepath.Join(state, "body")
			writeFile(t, body, test.body)
			writeExecutable(t, filepath.Join(tools, "gh"), `#!/bin/sh
printf '%s\n' "$*" >> "$GH_LOG"
case "$*" in
  *--json*) [ "$GH_FAIL" != read ] || exit 1; cat "$GH_BODY"; echo . ;;
  *--notes-file*) cat > "$GH_BODY.new"; [ "$GH_FAIL" != edit ] || exit 1; mv "$GH_BODY.new" "$GH_BODY" ;;
esac
`)
			publish := func(fail string) error {
				writeFile(t, log, "")
				command := releaseStepCommand(t, "Publish GitHub release", workspace,
					"TAG=v1.2.3", "NOTES="+notes, "GH_LOG="+log, "GH_BODY="+body, "GH_FAIL="+fail,
					"PATH="+tools+":"+os.Getenv("PATH"))
				output, err := command.CombinedOutput()
				t.Logf("publish: %v: %s", err, output)
				return err
			}
			check := func(wantBody, wantCalls string) {
				t.Helper()
				if got := readFile(t, body); got != wantBody {
					t.Errorf("release notes are %q, want %q", got, wantBody)
				}
				if got := readFile(t, log); got != wantCalls {
					t.Errorf("gh was called with:\n%s\nwant:\n%s", got, wantCalls)
				}
			}

			if err := publish(test.fail); (err != nil) != (test.fail != "") {
				t.Errorf("publish returned %v", err)
			}
			check(test.wantBody, test.wantCalls)
			if _, err := os.Stat(filepath.Join(workspace, "evaluated")); err == nil {
				t.Error("the shell ran a command from the release notes")
			}

			// A retry adds the notice only when the first run did not.
			retryBody, retryCalls := test.wantBody, view+read+upload
			if test.fail != "" {
				retryBody, retryCalls = notes+"\n\n"+test.body, view+read+edit+upload
			}
			if err := publish(""); err != nil {
				t.Errorf("retry returned %v", err)
			}
			check(retryBody, retryCalls)
		})
	}
}

// The publish step's NOTES, folded as YAML folds them.
func linuxAppNotes(t *testing.T) string {
	t.Helper()
	_, notes, found := strings.Cut(releaseStep(t, "Publish GitHub release"), "          NOTES: >-\n")
	if !found {
		t.Fatal("publish step has no NOTES")
	}
	notes, _, _ = strings.Cut(notes, "\n        run: |")
	return strings.Join(strings.Fields(notes), " ")
}

func runReleaseStep(t *testing.T, name, directory string, environment ...string) {
	t.Helper()
	if output, err := releaseStepCommand(t, name, directory, environment...).CombinedOutput(); err != nil {
		t.Fatalf("release step %q: %v: %s", name, err, output)
	}
}

// A step's script, run as GitHub runs `shell: bash`.
func releaseStepCommand(t *testing.T, name, directory string, environment ...string) *exec.Cmd {
	t.Helper()
	_, script, found := strings.Cut(releaseStep(t, name), "\n        run: |\n")
	if !found {
		t.Fatalf("release step %q has no script", name)
	}
	command := exec.Command("bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", script)
	command.Dir = directory
	command.Env = append(os.Environ(), environment...)
	return command
}

func releaseStep(t *testing.T, name string) string {
	t.Helper()
	for _, step := range strings.Split(releaseJob(t, "release"), "\n      - ")[1:] {
		if strings.HasPrefix(step, "name: "+name+"\n") {
			// A comment above the next step is not part of this one.
			step, _, _ = strings.Cut(step, "\n\n      #")
			return step
		}
	}
	t.Fatalf("release job has no step %q", name)
	return ""
}

func releaseJob(t *testing.T, name string) string {
	t.Helper()
	_, body, found := strings.Cut(readRepositoryFile(t, ".github", "workflows", "release.yml"), "\n  "+name+":\n")
	if !found {
		t.Fatalf("release.yml has no %s job", name)
	}
	if end := regexp.MustCompile(`(?m)^  [a-z-]+:$`).FindStringIndex(body); end != nil {
		body = body[:end[0]]
	}
	return body
}

func TestCaskTemplateMatchesMenuBarAppBundle(t *testing.T) {
	cask := readRepositoryFile(t, "Casks", "kamui.rb")
	infoPlist := readRepositoryFile(t, "desktop", "Resources", "Info.plist")
	buildScript := readRepositoryFile(t, "scripts", "build-macos-app.sh")

	if !strings.Contains(buildScript, `archive="${output_root}/Kamui_${version}_macos.zip"`) ||
		!strings.Contains(cask, `/v#{version}/Kamui_#{version}_macos.zip"`) {
		t.Fatal("cask URL does not name the archive produced by scripts/build-macos-app.sh")
	}
	const bundleID = "io.github.narasaka.kamui"
	if !strings.Contains(infoPlist, "<string>"+bundleID+"</string>") {
		t.Fatalf("Info.plist does not use bundle identifier %s", bundleID)
	}
	if !strings.Contains(infoPlist, "<key>CFBundleIconFile</key>\n\t<string>AppIcon</string>") ||
		!strings.Contains(buildScript, `"${app}/Contents/Resources/AppIcon.icns"`) {
		t.Fatal("app bundle does not ship and declare AppIcon.icns")
	}
	if _, err := os.Stat(filepath.Join(filepath.Dir(mustGetwd(t)), "desktop", "Resources", "AppIcon.icns")); err != nil {
		t.Fatalf("app icon is missing: %v", err)
	}
	if !strings.Contains(buildScript, `"${app}/Contents/Helpers/kamui"`) {
		t.Fatal("build-macos-app.sh does not bundle kamui where the cask links it from")
	}
	for _, want := range []string{
		`cask "kamui" do`,
		`app "Kamui.app"`,
		`binary "#{appdir}/Kamui.app/Contents/Helpers/kamui"`,
		`quit: "` + bundleID + `"`,
		bundleID + `.plist"`,
	} {
		if !strings.Contains(cask, want) {
			t.Fatalf("cask template missing %q", want)
		}
	}
	// The cask carries its own kamui; depending on the formula would install a
	// second, separately versioned copy.
	if strings.Contains(cask, "depends_on formula:") {
		t.Fatal("cask template depends on a formula")
	}
}

// The app's bundled kamui must have the same build identity as the release's
// formula and binaries, or the two would replace each other's controller.
func TestMenuBarAppBundlesCLIWithReleaseBuildIdentity(t *testing.T) {
	buildScript := readRepositoryFile(t, "scripts", "build-macos-app.sh")
	packageScript := readRepositoryFile(t, "scripts", "package.sh")
	workflow := readRepositoryFile(t, ".github", "workflows", "release.yml")

	for _, want := range []string{
		`build_date="${KAMUI_BUILD_DATE:-unknown}"`,
		"version.Version=${version} -X github.com/narasaka/kamui/internal/version.Commit=${commit} -X github.com/narasaka/kamui/internal/version.BuildDate=${build_date}",
	} {
		if !strings.Contains(buildScript, want) || !strings.Contains(packageScript, want) {
			t.Fatalf("build-macos-app.sh and package.sh do not both contain %q", want)
		}
	}
	if !strings.Contains(buildScript, `"${app}/Contents/Helpers/kamui"`) {
		t.Fatal("build-macos-app.sh does not bundle kamui in Contents/Helpers")
	}
	var appStep string
	for _, step := range strings.Split(workflow, "\n      - ")[1:] {
		if strings.Contains(step, "build-macos-app.sh") {
			appStep = step
		}
	}
	for _, want := range []string{
		"KAMUI_BUILD_COMMIT: ${{ needs.validate.outputs.commit }}",
		"KAMUI_BUILD_DATE: ${{ needs.validate.outputs.build_date }}",
	} {
		if !strings.Contains(appStep, want) {
			t.Fatalf("release workflow's app build step lacks %q", want)
		}
	}
}

func mustGetwd(t *testing.T) string {
	t.Helper()
	directory, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	return directory
}

func readRepositoryFile(t *testing.T, elements ...string) string {
	t.Helper()
	scriptsRoot, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	contents, err := os.ReadFile(filepath.Join(append([]string{filepath.Dir(scriptsRoot)}, elements...)...))
	if err != nil {
		t.Fatal(err)
	}
	return string(contents)
}
