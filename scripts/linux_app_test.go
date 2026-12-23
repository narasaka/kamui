package scripts_test

import (
	"archive/tar"
	"compress/gzip"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"testing"
)

// The files that the archive and an install put under a prefix.
var linuxAppFiles = []string{
	"bin/kamui",
	"bin/kamui-app",
	"share/applications/dev.narasaka.kamui.desktop",
	"share/icons/hicolor/128x128/apps/dev.narasaka.kamui.png",
	"share/icons/hicolor/16x16/apps/dev.narasaka.kamui.png",
	"share/icons/hicolor/256x256/apps/dev.narasaka.kamui.png",
	"share/icons/hicolor/32x32/apps/dev.narasaka.kamui.png",
	"share/icons/hicolor/512x512/apps/dev.narasaka.kamui.png",
	"share/icons/hicolor/64x64/apps/dev.narasaka.kamui.png",
	"share/icons/hicolor/scalable/apps/dev.narasaka.kamui.svg",
	"share/licenses/kamui/LICENSE",
}

func TestBuildLinuxAppArchiveUnpacksIntoAPrefix(t *testing.T) {
	outputRoot := t.TempDir()
	output, err := runBuildLinuxApp(t, []string{"KAMUI_OUTPUT_ROOT=" + outputRoot}, "1.2.3")
	if err != nil {
		t.Fatalf("build-linux-app.sh: %v: %s", err, output)
	}

	archive := filepath.Join(outputRoot, "Kamui_1.2.3_linux_"+runtime.GOARCH+".tar.gz")
	file, err := os.Open(archive)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = file.Close() }()
	compressed, err := gzip.NewReader(file)
	if err != nil {
		t.Fatal(err)
	}
	reader := tar.NewReader(compressed)
	var names []string
	for {
		header, err := reader.Next()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			t.Fatal(err)
		}
		// tar applies a directory entry's mode to a directory that already
		// exists, such as the user's ~/.local/share.
		if header.Typeflag != tar.TypeReg {
			t.Errorf("%s has type %q; the archive must hold only regular files", header.Name, header.Typeflag)
		}
		want := int64(0o644)
		if strings.HasPrefix(header.Name, "bin/") {
			want = 0o755
		}
		if header.Mode != want || header.Uid != 0 || header.Gid != 0 {
			t.Errorf("%s has mode %o and owner %d:%d, want %o and 0:0", header.Name, header.Mode, header.Uid, header.Gid, want)
		}
		names = append(names, header.Name)
	}
	if !slices.Equal(names, linuxAppFiles) {
		t.Errorf("archive holds %q, want %q", names, linuxAppFiles)
	}

	prefix := t.TempDir()
	if output, err := exec.Command("tar", "-xzf", archive, "-C", prefix).CombinedOutput(); err != nil {
		t.Fatalf("unpack archive: %v: %s", err, output)
	}
	checkLinuxAppVersions(t, prefix)
	checkLinuxAppLauncher(t, prefix)
}

func TestInstallLinuxAppReplacesAnOlderInstall(t *testing.T) {
	home := t.TempDir()
	prefix := filepath.Join(home, ".local")
	if err := os.MkdirAll(filepath.Join(prefix, "bin"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(prefix, "share"), 0o700); err != nil {
		t.Fatal(err)
	}
	writeFile(t, filepath.Join(prefix, "bin", "kamui"), "older build")

	// zsh leaves the tilde in `make install-linux-app PREFIX=~/.local`.
	output, err := runBuildLinuxApp(t, []string{"HOME=" + home}, "1.2.3", "--install", "~/.local/")
	if err != nil {
		t.Fatalf("build-linux-app.sh --install: %v: %s", err, output)
	}
	var installed []string
	if err := filepath.WalkDir(prefix, func(path string, entry os.DirEntry, err error) error {
		if err == nil && !entry.IsDir() {
			name, _ := filepath.Rel(prefix, path)
			installed = append(installed, name)
		}
		return err
	}); err != nil {
		t.Fatal(err)
	}
	slices.Sort(installed)
	if !slices.Equal(installed, linuxAppFiles) {
		t.Errorf("install wrote %q, want %q", installed, linuxAppFiles)
	}
	if info, err := os.Stat(filepath.Join(prefix, "share")); err != nil || info.Mode().Perm() != 0o700 {
		t.Errorf("install changed the permissions of an existing folder: %v, %v", info.Mode(), err)
	}
	if !strings.Contains(string(output), "put "+prefix+"/bin first on PATH") {
		t.Errorf("install did not say that its bin folder is not on PATH:\n%s", output)
	}
	checkLinuxAppVersions(t, prefix)

	output, err = runBuildLinuxApp(t, []string{"PATH=" + filepath.Join(prefix, "bin") + ":" + os.Getenv("PATH")}, "1.2.3", "--install", prefix)
	if err != nil {
		t.Fatalf("reinstall: %v: %s", err, output)
	}
	if strings.Contains(string(output), "note:") {
		t.Errorf("install warned about PATH although it finds the installed kamui:\n%s", output)
	}
}

func TestInstallLinuxAppLauncherNamesItsOwnApp(t *testing.T) {
	root := t.TempDir()
	output, err := runBuildLinuxApp(t, nil, "1.2.3", "--install", root+"/a b;&'é$HOME`id`\"\\s")
	if err != nil {
		t.Fatalf("build-linux-app.sh --install: %v: %s", err, output)
	}
	prefix := filepath.Join(root, "a b;&'é$HOME`id`\"\\s")
	entry := readFile(t, linuxDesktopEntry(prefix))
	want := "\nExec=\"" + root + `/a b;&'é\\$HOME\\` + "`id\\\\`" + `\\"\\\\s/bin/kamui-app"` + "\n"
	if !strings.Contains(entry, want) || strings.Count(entry, "Exec=") != 1 {
		t.Errorf("installed desktop entry lacks the one line %q:\n%s", strings.TrimSpace(want), entry)
	}
	validateDesktopEntry(t, linuxDesktopEntry(prefix))
	checkLinuxAppLauncher(t, prefix)
}

func TestInstallLinuxAppRejectsPrefixesThatDesktopsCannotStart(t *testing.T) {
	for _, name := range []string{"100%", "a=b", "a\nb", "trailing\n", "a\x01b", "a\xffb"} {
		root := t.TempDir()
		output, err := runBuildLinuxApp(t, nil, "1.2.3", "--install", filepath.Join(root, name))
		if err == nil || !strings.Contains(string(output), "desktops cannot start an app from a PREFIX") {
			t.Errorf("install under %q: err %v, output %q", name, err, output)
		}
		if entries, err := os.ReadDir(root); err != nil || len(entries) > 0 {
			t.Errorf("rejected install under %q left %v (err %v)", name, entries, err)
		}
	}
}

func TestBuildLinuxAppRejectsBadArguments(t *testing.T) {
	for _, arguments := range [][]string{
		{},
		{"v1.2.3"},
		{"1.2"},
		{"1.2.3", "--install"},
		{"1.2.3", "--install", ""},
		{"1.2.3", "--install", "relative"},
		{"1.2.3", "--prefix", "/tmp"},
	} {
		if output, err := runBuildLinuxApp(t, nil, arguments...); err == nil {
			t.Errorf("build-linux-app.sh accepted %q: %s", arguments, output)
		}
	}
}

// The desktop finds the window's name and icon by its application ID.
func TestLinuxDesktopEntryMatchesInstalledFiles(t *testing.T) {
	const appID = "dev.narasaka.kamui"
	entry := readRepositoryFile(t, "packaging", "linux", appID+".desktop")
	for _, want := range []string{"\nIcon=" + appID + "\n", "\nStartupWMClass=" + appID + "\n"} {
		if !strings.Contains(entry, want) {
			t.Errorf("desktop entry lacks %q", strings.TrimSpace(want))
		}
	}
	// StartupNotify=true promises that every launch ends its startup
	// notification. Rune drops the ID when it reopens an existing X11 window.
	if strings.Contains(entry, "\nStartupNotify=true\n") {
		t.Error("desktop entry promises startup notification, which reopening an X11 window does not complete")
	}
	validateDesktopEntry(t, filepath.Join(filepath.Dir(mustGetwd(t)), "packaging", "linux", appID+".desktop"))
}

// Without its own path, the entry must not take the root folder for its prefix:
// /bin can hold another kamui-app than the one the user put first on PATH.
func TestLinuxDesktopEntryWithoutItsPathUsesPATH(t *testing.T) {
	// On macOS, gio launch always fails, even when Homebrew installed gio.
	if runtime.GOOS != "linux" {
		t.Skip("the desktop entry is only for Linux")
	}
	gio, err := exec.LookPath("gio")
	if err != nil {
		t.Skip("gio is not installed")
	}
	root, onPath, home := t.TempDir(), t.TempDir(), t.TempDir()
	writeExecutable(t, filepath.Join(root, "kamui-app"), "#!/bin/sh\necho app in /bin\n")
	writeExecutable(t, filepath.Join(onPath, "kamui-app"), "#!/bin/sh\necho app on PATH\n")
	entry := readRepositoryFile(t, "packaging", "linux", "dev.narasaka.kamui.desktop")
	// A test can't write to /bin, so the entry looks in root instead.
	entry = strings.Replace(entry, "}/bin/kamui-app", "}"+root+"/kamui-app", 1)
	if !strings.Contains(entry, root) || !strings.Contains(entry, " sh %k\n") {
		t.Fatalf("desktop entry does not find its app from %%k:\n%s", entry)
	}
	for _, argument := range []string{"", ` ""`, " dev.narasaka.kamui.desktop"} {
		path := filepath.Join(t.TempDir(), "kamui.desktop")
		writeFile(t, path, strings.Replace(entry, " sh %k\n", " sh"+argument+"\n", 1))
		command := exec.Command(gio, "launch", path)
		command.Env = []string{"HOME=" + home, "PATH=" + onPath + ":/usr/bin:/bin"}
		output, err := command.Output()
		if err != nil || string(output) != "app on PATH\n" {
			t.Errorf("with %q for %%k, the desktop entry started %q (err %v)", argument, output, err)
		}
	}
}

// The AUR reads .SRCINFO, not PKGBUILD.
func TestArchRecipeMatchesItsSourceInfo(t *testing.T) {
	want := withoutPackageVersion(readRepositoryFile(t, "packaging", "arch", ".SRCINFO"))
	recipe := readRepositoryFile(t, "packaging", "arch", "PKGBUILD")
	if sourceInfo := archSourceInfo(t, recipe); withoutPackageVersion(sourceInfo) != want {
		t.Errorf("packaging/arch/.SRCINFO is stale; run `makepkg --printsrcinfo > .SRCINFO` there. It should be:\n%s", sourceInfo)
	}

	for _, test := range []struct {
		name, line, replacement string
		matches                 bool
	}{
		{"version that makepkg wrote", `(?m)^pkgver=.*$`, "pkgver=9.8.7.r6.gabcdef0", true},
		{"release", `(?m)^pkgrel=.*$`, "pkgrel=99", false},
		{"dependency", `(?m)^  openssh$`, "  openssh\n  unlisted", false},
	} {
		line := regexp.MustCompile(test.line)
		if !line.MatchString(recipe) {
			t.Fatalf("PKGBUILD has no line for the %s case", test.name)
		}
		sourceInfo := archSourceInfo(t, line.ReplaceAllString(recipe, test.replacement))
		if matches := withoutPackageVersion(sourceInfo) == want; matches != test.matches {
			t.Errorf("PKGBUILD with a different %s matches .SRCINFO: %t, want %t", test.name, matches, test.matches)
		}
	}
}

func archSourceInfo(t *testing.T, recipe string) string {
	t.Helper()
	if _, err := exec.LookPath("makepkg"); err != nil {
		t.Skip("makepkg is not installed")
	}
	directory := t.TempDir()
	writeFile(t, filepath.Join(directory, "PKGBUILD"), recipe)
	command := exec.Command("makepkg", "--printsrcinfo")
	command.Dir = directory
	output, err := command.Output()
	if err != nil {
		t.Fatalf("makepkg --printsrcinfo: %v", err)
	}
	return string(output)
}

// Building the package rewrites pkgver in the checkout's PKGBUILD, but not in
// its .SRCINFO.
func withoutPackageVersion(sourceInfo string) string {
	return regexp.MustCompile(`(?m)^\tpkgver = .*\n`).ReplaceAllString(sourceInfo, "")
}

// makepkg keeps its source folder between builds, so older builds there, even
// for another architecture, must not reach the next package.
func TestArchRecipePackagesOnlyTheLatestBuild(t *testing.T) {
	source, environment := linuxAppSource(t)
	sourceDirectory, packaged := filepath.Dir(source), t.TempDir()
	for _, architecture := range []string{"amd64", "arm64"} {
		writeFile(t, filepath.Join(sourceDirectory, "Kamui_0.0.0_linux_"+architecture+".tar.gz"), "older build")
	}

	// makepkg runs each function from srcdir with these variables set.
	recipe := filepath.Join(filepath.Dir(mustGetwd(t)), "packaging", "arch", "PKGBUILD")
	command := exec.Command("bash", "-euc", `source "$1"; (cd "$srcdir" && build); (cd "$srcdir" && package)`, "bash", recipe)
	command.Env = append(environment, "CARCH="+map[string]string{"amd64": "x86_64", "arm64": "aarch64"}[runtime.GOARCH], "srcdir="+sourceDirectory, "pkgdir="+packaged,
		"PATH="+filepath.Join(source, "tools")+":"+os.Getenv("PATH"))
	output, err := command.CombinedOutput()
	if err != nil {
		t.Fatalf("build and package: %v: %s", err, output)
	}
	// The build folders are not where pacman installs the programs.
	entry := readFile(t, linuxDesktopEntry(filepath.Join(packaged, "usr")))
	if entry != readRepositoryFile(t, "packaging", "linux", "dev.narasaka.kamui.desktop") {
		t.Errorf("package does not hold the relocatable desktop entry:\n%s", entry)
	}
	var files []string
	if err := filepath.WalkDir(packaged, func(path string, entry os.DirEntry, err error) error {
		if err == nil && !entry.IsDir() {
			name, _ := filepath.Rel(packaged, path)
			files = append(files, name)
		}
		return err
	}); err != nil {
		t.Fatal(err)
	}
	var want []string
	for _, name := range linuxAppFiles {
		want = append(want, "usr/"+strings.Replace(name, "share/licenses/kamui/", "share/licenses/kamui-git/", 1))
	}
	slices.Sort(files)
	slices.Sort(want)
	if !slices.Equal(files, want) {
		t.Errorf("package holds %q, want %q", files, want)
	}
}

func runBuildLinuxApp(t *testing.T, environment []string, arguments ...string) ([]byte, error) {
	t.Helper()
	source, buildEnvironment := linuxAppSource(t)
	command := exec.Command(filepath.Join(source, "scripts", "build-linux-app.sh"), arguments...)
	command.Dir = source
	command.Env = append(buildEnvironment, environment...)
	path := os.Getenv("PATH")
	for _, variable := range environment {
		if value, found := strings.CutPrefix(variable, "PATH="); found {
			path = value
		}
	}
	command.Env = append(command.Env, "PATH="+filepath.Join(source, "tools")+":"+path)
	return command.CombinedOutput()
}

// linuxAppSource returns a copy of the build script and its inputs, and the
// environment to run it in. The copy's tools folder, which belongs first on
// PATH, has a stand-in for cargo: the real app takes minutes to build, which
// CI's linux-app job does.
func linuxAppSource(t *testing.T) (source string, environment []string) {
	t.Helper()
	if runtime.GOOS != "linux" {
		t.Skip("the Linux app builds only on Linux")
	}
	// Copy the script's inputs, so the stand-in's output stays out of the
	// repository's desktop/target. packaging/arch is not one of them, and can
	// hold gigabytes of makepkg output.
	repositoryRoot := filepath.Dir(mustGetwd(t))
	source = filepath.Join(t.TempDir(), "kamui")
	for _, directory := range []string{"cmd", "internal", filepath.Join("packaging", "linux"), filepath.Join("assets", "brand")} {
		if err := os.CopyFS(filepath.Join(source, directory), os.DirFS(filepath.Join(repositoryRoot, directory))); err != nil {
			t.Fatal(err)
		}
	}
	for _, directory := range []string{"desktop", "scripts", "tools"} {
		if err := os.Mkdir(filepath.Join(source, directory), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for _, name := range []string{"go.mod", "go.sum", "LICENSE"} {
		writeFile(t, filepath.Join(source, name), readRepositoryFile(t, name))
	}
	writeExecutable(t, filepath.Join(source, "scripts", "build-linux-app.sh"), readRepositoryFile(t, "scripts", "build-linux-app.sh"))
	writeExecutable(t, filepath.Join(source, "tools", "cargo"), `#!/bin/sh
set -eu
[ "$(basename "$PWD")" = desktop ]
while [ $# -gt 0 ]; do
  case "$1" in
    --target) target="$2" ;;
    --target-dir) directory="$2" ;;
  esac
  shift
done
mkdir -p "$directory/$target/release"
printf '#!/bin/sh\necho "kamui-app %s"\n' "$KAMUI_APP_VERSION" > "$directory/$target/release/kamui-app"
`)

	// Keep Go's caches where they are when a test changes HOME.
	caches, err := exec.Command("go", "env", "GOMODCACHE", "GOCACHE").Output()
	if err != nil {
		t.Fatal(err)
	}
	moduleCache, buildCache, _ := strings.Cut(strings.TrimSpace(string(caches)), "\n")

	return source, append(os.Environ(),
		"GOMODCACHE="+moduleCache,
		"GOCACHE="+buildCache,
		"KAMUI_BUILD_COMMIT="+tapTestCommit,
		"KAMUI_BUILD_DATE="+tapTestBuildDate,
		"SOURCE_DATE_EPOCH=1700000000",
	)
}

func checkLinuxAppVersions(t *testing.T, prefix string) {
	t.Helper()
	app, err := exec.Command(filepath.Join(prefix, "bin", "kamui-app")).CombinedOutput()
	if err != nil || string(app) != "kamui-app 1.2.3\n" {
		t.Errorf("kamui-app was built as %q (err %v), want version 1.2.3", app, err)
	}
	cli, err := exec.Command(filepath.Join(prefix, "bin", "kamui"), "--version").CombinedOutput()
	if err != nil || string(cli) != "v1.2.3\n" {
		t.Errorf("kamui --version printed %q (err %v), want v1.2.3", cli, err)
	}
	if !strings.Contains(readFile(t, filepath.Join(prefix, "bin", "kamui")), tapTestCommit) {
		t.Errorf("kamui was built without commit %s, so its controller identity differs from the release's CLI", tapTestCommit)
	}
}

func linuxDesktopEntry(prefix string) string {
	return filepath.Join(prefix, "share", "applications", "dev.narasaka.kamui.desktop")
}

// checkLinuxAppLauncher starts the menu entry under prefix as GLib desktops do.
// The session's PATH can lack the prefix, or hold another kamui-app.
func checkLinuxAppLauncher(t *testing.T, prefix string) {
	t.Helper()
	gio, err := exec.LookPath("gio")
	if err != nil {
		t.Log("gio is not installed; not starting the desktop entry")
		return
	}
	other, home := t.TempDir(), t.TempDir()
	writeExecutable(t, filepath.Join(other, "kamui-app"), "#!/bin/sh\necho another app\n")
	launch := func(entry, path string) string {
		command := exec.Command(gio, "launch", entry)
		command.Env = []string{"HOME=" + home, "PATH=" + path}
		output, err := command.Output()
		if err != nil {
			t.Errorf("gio launch %q with PATH=%s: %v", entry, path, err)
		}
		return string(output)
	}
	for _, path := range []string{"/usr/bin:/bin", other + ":/usr/bin:/bin"} {
		if output := launch(linuxDesktopEntry(prefix), path); output != "kamui-app 1.2.3\n" {
			t.Errorf("with PATH=%s, the desktop entry under %q started %q", path, prefix, output)
		}
	}
}

func validateDesktopEntry(t *testing.T, path string) {
	t.Helper()
	if _, err := exec.LookPath("desktop-file-validate"); err != nil {
		t.Log("desktop-file-validate is not installed")
		return
	}
	if output, err := exec.Command("desktop-file-validate", path).CombinedOutput(); err != nil || len(output) > 0 {
		t.Errorf("desktop-file-validate: %v: %s", err, output)
	}
}

func writeExecutable(t *testing.T, path, contents string) {
	t.Helper()
	writeFile(t, path, contents)
	if err := os.Chmod(path, 0o755); err != nil {
		t.Fatal(err)
	}
}
