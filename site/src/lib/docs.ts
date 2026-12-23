export const REPO_URL = "https://github.com/narasaka/kamui";

// Docs published on the site, in navigation order. Each slug names a file in
// the repository's docs/ directory; the site renders that file at build time.
export const DOCS = [
  {
    slug: "how-it-works",
    label: "How it works",
    description: "The SSH connection, port mirroring, reconnects, and the dedicated browser.",
  },
  {
    slug: "install",
    label: "Install",
    description: "Installing, upgrading, and uninstalling the app and the CLI on macOS and Linux.",
  },
  {
    slug: "cli",
    label: "CLI",
    description: "Every command, flag, and exit code.",
  },
  {
    slug: "configuration",
    label: "Configuration",
    description: "The optional config file and the port policy.",
  },
  {
    slug: "menu-bar-app",
    label: "Menu bar app",
    description: "Sessions and ports from the macOS menu bar.",
  },
  {
    slug: "linux-app",
    label: "Linux app",
    description: "Sessions and ports in a window on Linux, with a tray icon where there is a tray.",
  },
] as const;
