// Package cliapp adapts Kamui's command interface to urfave/cli.
package cliapp

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"strings"
	"text/tabwriter"

	kamuiapp "github.com/narasaka/kamui/internal/app"
	"github.com/narasaka/kamui/internal/askpass"
	"github.com/narasaka/kamui/internal/browser"
	"github.com/narasaka/kamui/internal/mirror"
	"github.com/narasaka/kamui/internal/proxy"
	"github.com/narasaka/kamui/internal/session"
	"github.com/narasaka/kamui/internal/version"
	cli "github.com/urfave/cli/v3"
)

func init() {
	cli.VersionPrinter = func(cmd *cli.Command) {
		value := cmd.Version
		if value != "dev" && !strings.HasPrefix(value, "v") {
			value = "v" + value
		}
		_, _ = fmt.Fprintln(cmd.Root().Writer, value)
	}
}

// Streams are the standard streams visible to a command invocation.
type Streams struct {
	In     io.Reader
	Out    io.Writer
	ErrOut io.Writer
	// Prompter answers OpenSSH prompts. Nil means this invocation cannot.
	Prompter askpass.Prompter
}

// NewCommand returns Kamui's complete command grammar.
func NewCommand(streams Streams) *cli.Command {
	return NewCommandWithApplication(nil, streams)
}

// NewCommandWithApplication returns the command grammar wired to Kamui.
func NewCommandWithApplication(application *kamuiapp.Application, streams Streams) *cli.Command {
	progressWriter := streams.ErrOut
	if progressWriter == nil {
		progressWriter = streams.Out
	}
	prompter := streams.Prompter
	command := &cli.Command{
		Name:      "kamui",
		Version:   version.Version,
		Usage:     "mirror a remote SSH host's loopback TCP services on this machine",
		ArgsUsage: "SSH_DESTINATION",
		Reader:    streams.In,
		Writer:    streams.Out,
		ErrWriter: streams.ErrOut,
		Flags:     mirrorPortFlags(),
		Action: func(ctx context.Context, cmd *cli.Command) error {
			if cmd.NArg() == 0 {
				return cli.ShowRootCommandHelp(cmd)
			}
			if err := exactlyOneDestination(cmd); err != nil {
				return err
			}
			destination, err := session.ParseDestination(cmd.Args().First())
			if err != nil {
				return err
			}
			if application == nil {
				return notImplemented("mirror")
			}
			progress := newConnectionProgress(progressWriter)
			if err := progress.start(destination.String()); err != nil {
				return err
			}
			result, err := application.Execute(ctx, kamuiapp.Request{
				Operation: kamuiapp.Mirror, Destination: destination.String(),
				IncludePorts: cmd.StringSlice("include-port"), ExcludePorts: cmd.StringSlice("exclude-port"),
				NonInteractive: cmd.Bool("non-interactive"),
				Prompter:       promptAfter(progress.stop, prompter),
				Diagnostics:    streams.ErrOut,
			})
			clearErr := progress.stop()
			if err != nil {
				return err
			}
			if clearErr != nil {
				return clearErr
			}
			if err := printStatusesWithStyle(streams.Out, []session.SessionStatus{result.Session}, false, styleForWriter(streams.Out)); err != nil {
				return err
			}
			_, err = fmt.Fprintf(streams.Out, "\nTo disconnect, run: kamui stop %s\n", shellWord(destination.String()))
			return err
		},
	}

	command.Commands = []*cli.Command{
		{
			Name:      "browser",
			Usage:     "open a dedicated browser for remote loopback services",
			ArgsUsage: "SSH_DESTINATION",
			Flags: []cli.Flag{
				&cli.StringFlag{Name: "browser"},
				&cli.StringFlag{Name: "browser-family"},
				&cli.StringFlag{Name: "browser-loopback", Usage: "route dedicated-browser loopback using remote-only or local-first"},
				&cli.StringFlag{Name: "loopback", Usage: "deprecated alias for --browser-loopback"},
			},
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := exactlyOneDestination(cmd); err != nil {
					return err
				}
				destination, err := session.ParseDestination(cmd.Args().First())
				if err != nil {
					return err
				}
				if application == nil {
					if _, err := browserLoopbackValue(cmd, streams.ErrOut); err != nil {
						return err
					}
					return notImplemented("ensure")
				}
				loopback, err := browserLoopbackValue(cmd, streams.ErrOut)
				if err != nil {
					return err
				}
				result, err := application.Execute(ctx, kamuiapp.Request{
					Operation:   kamuiapp.Ensure,
					Destination: destination.String(),
					Browser:     browser.Selection{Explicit: cmd.String("browser"), Family: cmd.String("browser-family")},
					Loopback:    loopback,
					Prompter:    prompter,
					Diagnostics: streams.ErrOut,
				})
				if err != nil {
					return err
				}
				_, err = fmt.Fprintf(streams.Out, "%s connected; proxy %s; browser %s\n", destination, result.Session.Proxy, result.Session.Browser)
				if err == nil && streams.ErrOut != nil && (result.ShowSecurityWarning || result.Session.LoopbackMode == proxy.LocalFirst) {
					warning := "WARNING: Remote content receives localhost origin trust in this dedicated profile; genuine local-machine localhost is unavailable there."
					if result.Session.LoopbackMode == proxy.LocalFirst {
						warning = "WARNING: Remote content receives localhost origin trust and may access genuine local-machine localhost services in local-first mode."
					}
					_, err = fmt.Fprintln(streams.ErrOut, warning)
				}
				return err
			},
		},
		{
			Name:      "mirror",
			Usage:     "mirror remote TCP listeners on local loopback",
			ArgsUsage: "SSH_DESTINATION",
			Flags: append(mirrorPortFlags(), &cli.BoolFlag{
				Name:  "json-prompts",
				Usage: "relay OpenSSH prompts as JSON lines on stdout and read answers from stdin",
				Local: true,
			}),
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := exactlyOneDestination(cmd); err != nil {
					return err
				}
				jsonPrompts := cmd.Bool("json-prompts")
				if jsonPrompts && cmd.Bool("non-interactive") {
					return fmt.Errorf("use either --json-prompts or --non-interactive, not both")
				}
				if application == nil {
					return notImplemented("mirror")
				}
				requestPrompter, summary := prompter, streams.Out
				if jsonPrompts {
					// Standard output carries only the prompt protocol.
					input := streams.In
					if input == nil {
						input = strings.NewReader("")
					}
					requestPrompter, summary = askpass.JSONLines(input, streams.Out), progressWriter
				}
				result, err := application.Execute(ctx, kamuiapp.Request{
					Operation: kamuiapp.Mirror, Destination: cmd.Args().First(),
					IncludePorts: cmd.StringSlice("include-port"), ExcludePorts: cmd.StringSlice("exclude-port"),
					NonInteractive: cmd.Bool("non-interactive"),
					Prompter:       requestPrompter,
					PromptStreams:  jsonPrompts,
					Diagnostics:    streams.ErrOut,
				})
				if err != nil {
					return err
				}
				_, err = fmt.Fprintf(summary, "%s mirroring enabled; mirrored %s; excluded %s; conflicts %s\n",
					cmd.Args().First(), formatPorts(result.Session.Mirror.MirroredPorts), formatPorts(result.Session.Mirror.ExcludedPorts), formatConflicts(result.Session.Mirror.ConflictedPorts))
				return err
			},
		},
		{
			Name:  "logs",
			Usage: "show OpenSSH background diagnostics",
			Flags: []cli.Flag{
				&cli.BoolFlag{Name: "follow", Aliases: []string{"f"}},
				&cli.IntFlag{Name: "lines", Aliases: []string{"n"}, Value: 100},
			},
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := noArguments(cmd); err != nil {
					return err
				}
				if cmd.Int("lines") < 0 {
					return fmt.Errorf("logs --lines cannot be negative")
				}
				if application == nil {
					return notImplemented("logs")
				}
				return application.StreamLogs(ctx, streams.Out, cmd.Bool("follow"), cmd.Int("lines"))
			},
		},
		{
			Name:      "status",
			Usage:     "show session status",
			ArgsUsage: "[SSH_DESTINATION]",
			Flags: []cli.Flag{
				&cli.BoolFlag{Name: "verbose"},
				&cli.BoolFlag{Name: "json", Usage: "print machine-readable status"},
			},
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := atMostOneDestination(cmd); err != nil {
					return err
				}
				if application == nil {
					return notImplemented("status")
				}
				result, err := application.Execute(ctx, kamuiapp.Request{Operation: kamuiapp.Status, Destination: cmd.Args().First()})
				if err != nil {
					return err
				}
				if cmd.Bool("json") {
					statuses := result.Sessions
					if cmd.NArg() != 0 {
						statuses = []session.SessionStatus{result.Session}
					}
					return printStatusJSON(streams.Out, statuses)
				}
				if cmd.NArg() == 0 {
					return printStatusesWithStyle(streams.Out, result.Sessions, cmd.Bool("verbose"), styleForWriter(streams.Out))
				}
				return printStatusesWithStyle(streams.Out, []session.SessionStatus{result.Session}, cmd.Bool("verbose"), styleForWriter(streams.Out))
			},
		},
		{
			Name:      "stop",
			Usage:     "stop one or all sessions, or some of a session's ports",
			ArgsUsage: "SSH_DESTINATION",
			Flags: []cli.Flag{
				&cli.BoolFlag{Name: "all"},
				&cli.StringSliceFlag{Name: "port", Usage: "stop mirroring a port or inclusive port range for the rest of the session (repeatable)"},
				&cli.BoolFlag{Name: "save", Usage: "with --port, also exclude the ports from this destination's later sessions in the configuration file"},
			},
			Action: func(ctx context.Context, cmd *cli.Command) error {
				ports := cmd.StringSlice("port")
				if cmd.Bool("save") && len(ports) == 0 {
					return fmt.Errorf("stop --save requires --port")
				}
				if len(ports) > 0 {
					if cmd.Bool("all") {
						return fmt.Errorf("stop accepts either --port or --all, not both")
					}
					if err := exactlyOneDestination(cmd); err != nil {
						return err
					}
					if application == nil {
						return notImplemented("stop")
					}
					result, err := application.Execute(ctx, kamuiapp.Request{
						Operation: kamuiapp.Stop, Destination: cmd.Args().First(),
						StopPorts: ports, SavePorts: cmd.Bool("save"),
					})
					if err != nil {
						return err
					}
					return printStoppedPorts(streams.Out, cmd.Args().First(), ports, result)
				}
				if cmd.Bool("all") {
					if cmd.NArg() != 0 {
						return fmt.Errorf("stop accepts either SSH_DESTINATION or --all, not both")
					}
					if application == nil {
						return notImplemented("stop")
					}
					_, err := application.Execute(ctx, kamuiapp.Request{Operation: kamuiapp.Stop, All: true})
					return err
				}
				if cmd.NArg() == 0 {
					if application == nil {
						return notImplemented("status")
					}
					result, err := application.Execute(ctx, kamuiapp.Request{Operation: kamuiapp.Status})
					if err != nil {
						return fmt.Errorf("list sessions available to stop: %w", err)
					}
					if len(result.Sessions) == 0 {
						return fmt.Errorf("no sessions to stop")
					}
					var message strings.Builder
					message.WriteString("Choose a session to stop:\n")
					for _, status := range result.Sessions {
						fmt.Fprintf(&message, "\n  %s  %s", status.Destination, sessionState(status.State))
					}
					message.WriteString("\n\nRun `kamui stop SSH_DESTINATION` or `kamui stop --all`.")
					return fmt.Errorf("%s", message.String())
				}
				if err := exactlyOneDestination(cmd); err != nil {
					return err
				}
				if application == nil {
					return notImplemented("stop")
				}
				_, err := application.Execute(ctx, kamuiapp.Request{Operation: kamuiapp.Stop, Destination: cmd.Args().First()})
				return err
			},
		},
		{
			Name:      "open",
			Usage:     "open URLs in a session browser",
			ArgsUsage: "SSH_DESTINATION [URL ...]",
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if cmd.NArg() < 1 {
					return fmt.Errorf("open requires SSH_DESTINATION")
				}
				if _, err := session.ParseDestination(cmd.Args().First()); err != nil {
					return err
				}
				if application == nil {
					return notImplemented("open")
				}
				_, err := application.Execute(ctx, kamuiapp.Request{
					Operation: kamuiapp.Open, Destination: cmd.Args().First(), URLs: cmd.Args().Slice()[1:],
				})
				return err
			},
		},
		{
			Name:      "doctor",
			Usage:     "diagnose SSH connectivity",
			ArgsUsage: "SSH_DESTINATION",
			Flags:     []cli.Flag{&cli.BoolFlag{Name: "json"}},
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := exactlyOneDestination(cmd); err != nil {
					return err
				}
				if application == nil {
					return notImplemented("doctor")
				}
				result, err := application.Execute(ctx, kamuiapp.Request{
					Operation: kamuiapp.Doctor, Destination: cmd.Args().First(), JSON: cmd.Bool("json"),
				})
				if err != nil {
					return err
				}
				_, err = io.WriteString(streams.Out, result.Output)
				return err
			},
		},
		{Name: "browsers", Usage: "list detected supported browsers", Action: func(ctx context.Context, cmd *cli.Command) error {
			if err := noArguments(cmd); err != nil {
				return err
			}
			if application == nil {
				return notImplemented("browsers")
			}
			result, err := application.Execute(ctx, kamuiapp.Request{Operation: kamuiapp.Browsers})
			if err != nil {
				return err
			}
			for _, installation := range result.Installations {
				if _, err := fmt.Fprintf(streams.Out, "%s\t%s\n", installation.ID, installation.Executable); err != nil {
					return err
				}
			}
			return nil
		}},
		{
			Name:      "ssh-hook",
			Usage:     "activate a session from OpenSSH",
			ArgsUsage: "SSH_DESTINATION",
			Flags:     []cli.Flag{&cli.BoolFlag{Name: "verbose"}},
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := exactlyOneDestination(cmd); err != nil {
					return err
				}
				if application == nil {
					return notImplemented("ssh-hook")
				}
				_, err := application.Execute(ctx, kamuiapp.Request{
					Operation: kamuiapp.SSHHook, Destination: cmd.Args().First(),
				})
				if err == nil && cmd.Bool("verbose") {
					_, err = fmt.Fprintf(streams.Out, "Kamui activation requested for %s\n", cmd.Args().First())
				}
				return err
			},
		},
		{
			Name:      "print-ssh-config",
			Usage:     "print an OpenSSH LocalCommand snippet",
			ArgsUsage: "SSH_ALIAS",
			Action: func(ctx context.Context, cmd *cli.Command) error {
				if err := exactlyOneDestination(cmd); err != nil {
					return err
				}
				if application == nil {
					return notImplemented("print-ssh-config")
				}
				result, err := application.Execute(ctx, kamuiapp.Request{
					Operation: kamuiapp.PrintSSHConfig, Destination: cmd.Args().First(),
				})
				if err != nil {
					return err
				}
				_, err = io.WriteString(streams.Out, result.Output)
				return err
			},
		},
	}

	return command
}

// printStoppedPorts says what `stop --port` changed and how to undo it.
func printStoppedPorts(writer io.Writer, destination string, ports []string, result kamuiapp.Result) error {
	noun := "port"
	if len(ports) > 1 || strings.Contains(ports[0], "-") {
		noun = "ports"
	}
	list := strings.Join(ports, ", ")
	if result.Session.Destination.String() != "" {
		if _, err := fmt.Fprintf(writer, "Stopped mirroring %s %s for %s.\n", noun, list, destination); err != nil {
			return err
		}
		if result.SavedTo == "" {
			pronoun := "it"
			if noun == "ports" {
				pronoun = "them"
			}
			_, err := fmt.Fprintf(writer, "Run `kamui %s` again to mirror %s.\n", shellWord(destination), pronoun)
			return err
		}
	}
	if result.SavedTo == "" {
		return nil
	}
	if !result.SaveChanged {
		_, err := fmt.Fprintf(writer, "%s already makes later sessions to %s skip %s %s.\n", result.SavedTo, destination, noun, list)
		return err
	}
	_, err := fmt.Fprintf(writer, "Saved in %s: later sessions to %s skip %s %s.\n", result.SavedTo, destination, noun, list)
	return err
}

func mirrorPortFlags() []cli.Flag {
	return []cli.Flag{
		&cli.StringSliceFlag{Name: "include-port", Usage: "mirror a port or inclusive port range (repeatable)", Local: true},
		&cli.StringSliceFlag{Name: "exclude-port", Usage: "exclude a port or inclusive port range (repeatable)", Local: true},
		&cli.BoolFlag{Name: "non-interactive", Usage: "fail instead of letting OpenSSH prompt for authentication", Local: true},
	}
}

func printStatuses(writer io.Writer, statuses []session.SessionStatus, verbose bool) error {
	return printStatusesWithStyle(writer, statuses, verbose, terminalStyle{})
}

func printStatusesWithStyle(writer io.Writer, statuses []session.SessionStatus, verbose bool, style terminalStyle) error {
	var summary bytes.Buffer
	table := tabwriter.NewWriter(&summary, 0, 4, 2, ' ', 0)
	showBrowser := false
	for _, status := range statuses {
		if status.Browser != "" {
			showBrowser = true
			break
		}
	}
	header := "DESTINATION\tSTATE"
	if showBrowser {
		header = "DESTINATION\tSTATE\tBROWSER\tPROXY"
	}
	if _, err := fmt.Fprintln(table, header); err != nil {
		return err
	}
	for _, status := range statuses {
		browser := status.Browser
		if browser == "" {
			browser = "-"
		}
		if showBrowser {
			if _, err := fmt.Fprintf(table, "%s\t%s\t%s\t%s\n",
				status.Destination, displayedSessionState(status.State), browser, status.Proxy); err != nil {
				return err
			}
		} else if _, err := fmt.Fprintf(table, "%s\t%s\n",
			status.Destination, displayedSessionState(status.State)); err != nil {
			return err
		}
	}
	if err := table.Flush(); err != nil {
		return err
	}
	if _, err := io.WriteString(writer, style.statusSummary(summary.String())); err != nil {
		return err
	}

	wroteDetails := false
	for _, status := range statuses {
		if !hasStatusDetails(status, verbose) {
			continue
		}
		if !wroteDetails || len(statuses) > 1 {
			if _, err := fmt.Fprintln(writer); err != nil {
				return err
			}
		}
		if len(statuses) > 1 {
			if _, err := fmt.Fprintf(writer, "%s:\n", status.Destination); err != nil {
				return err
			}
		}
		if status.Mirror.Enabled || len(status.Mirror.MirroredPorts) > 0 || len(status.Mirror.ExcludedPorts) > 0 || len(status.Mirror.ConflictedPorts) > 0 || status.Mirror.LastError != nil {
			if err := writeWrappedStatusDetail(writer, "MIRRORED", portValues(status.Mirror.MirroredPorts), true); err != nil {
				return err
			}
			if err := writeWrappedStatusDetail(writer, "EXCLUDED", portValues(status.Mirror.ExcludedPorts), true); err != nil {
				return err
			}
			if err := writeWrappedStatusDetail(writer, "CONFLICTS", conflictValues(status.Mirror.ConflictedPorts), true); err != nil {
				return err
			}
			mirrorError := "-"
			if status.Mirror.LastError != nil {
				mirrorError = status.Mirror.LastError.Error()
			}
			if err := writeWrappedStatusDetail(writer, "MIRROR ERROR", strings.Fields(mirrorError), false); err != nil {
				return err
			}
		}
		if verbose && status.LastError != nil {
			if err := writeWrappedStatusDetail(writer, "LAST ERROR", strings.Fields(status.LastError.Error()), false); err != nil {
				return err
			}
		}
		wroteDetails = true
	}
	return nil
}

const statusLineWidth = 80
const statusDetailLabelWidth = len("MIRROR ERROR:")

func hasStatusDetails(status session.SessionStatus, verbose bool) bool {
	return status.Mirror.Enabled || len(status.Mirror.MirroredPorts) > 0 || len(status.Mirror.ExcludedPorts) > 0 || len(status.Mirror.ConflictedPorts) > 0 ||
		status.Mirror.LastError != nil || (verbose && status.LastError != nil)
}

func writeWrappedStatusDetail(writer io.Writer, label string, values []string, commaSeparated bool) error {
	prefix := fmt.Sprintf("%-*s ", statusDetailLabelWidth, label+":")
	if len(values) == 0 {
		_, err := fmt.Fprintln(writer, prefix+"-")
		return err
	}

	indent := strings.Repeat(" ", len(prefix))
	line := prefix
	valuesOnLine := 0
	for index, value := range values {
		token := value
		joiner := " "
		if commaSeparated && index < len(values)-1 {
			token += ","
		}
		if valuesOnLine == 0 {
			joiner = ""
		}
		if valuesOnLine > 0 && len(line)+len(joiner)+len(token) > statusLineWidth {
			if _, err := fmt.Fprintln(writer, line); err != nil {
				return err
			}
			line = indent + token
			valuesOnLine = 1
			continue
		}
		line += joiner + token
		valuesOnLine++
	}
	_, err := fmt.Fprintln(writer, line)
	return err
}

func portValues(ports []uint16) []string {
	values := make([]string, 0, len(ports))
	for _, port := range ports {
		values = append(values, fmt.Sprint(port))
	}
	return values
}

func conflictValues(conflicts []mirror.Conflict) []string {
	values := make([]string, 0, len(conflicts))
	for _, conflict := range conflicts {
		values = append(values, fmt.Sprint(conflict.Port))
	}
	return values
}

func browserLoopbackValue(cmd *cli.Command, notices io.Writer) (string, error) {
	if cmd.IsSet("browser-loopback") && cmd.IsSet("loopback") {
		return "", fmt.Errorf("use either --browser-loopback or deprecated --loopback, not both")
	}
	if cmd.IsSet("loopback") {
		if notices != nil {
			_, _ = fmt.Fprintln(notices, "NOTICE: --loopback is deprecated; use --browser-loopback (dedicated browser only).")
		}
		return cmd.String("loopback"), nil
	}
	return cmd.String("browser-loopback"), nil
}

func formatPorts(ports []uint16) string {
	if len(ports) == 0 {
		return "-"
	}
	return strings.Join(portValues(ports), ",")
}

func formatConflicts(conflicts []mirror.Conflict) string {
	if len(conflicts) == 0 {
		return "-"
	}
	return strings.Join(conflictValues(conflicts), ",")
}

func sessionState(state session.SessionState) string {
	switch state {
	case session.SessionConnected:
		return "connected"
	case session.SessionConnecting:
		return "connecting"
	case session.SessionAuthenticationRequired:
		return "authentication-required"
	default:
		return "unavailable"
	}
}

func displayedSessionState(state session.SessionState) string {
	switch state {
	case session.SessionConnected:
		return "● connected"
	case session.SessionConnecting:
		return "○ connecting"
	case session.SessionAuthenticationRequired:
		return "✗ authentication-required"
	default:
		return "✗ unavailable"
	}
}

func exactlyOneDestination(cmd *cli.Command) error {
	if cmd.NArg() != 1 {
		return fmt.Errorf("%s requires exactly one SSH_DESTINATION", cmd.Name)
	}
	return nil
}

func atMostOneDestination(cmd *cli.Command) error {
	if cmd.NArg() > 1 {
		return fmt.Errorf("%s accepts at most one SSH_DESTINATION", cmd.Name)
	}
	return nil
}

func noArguments(cmd *cli.Command) error {
	if cmd.NArg() != 0 {
		return fmt.Errorf("%s does not accept arguments", cmd.Name)
	}
	return nil
}

func notImplemented(operation string) error {
	return fmt.Errorf("%s is not implemented", operation)
}

func shellWord(value string) string {
	const safe = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_@%+=:,./-"
	if strings.Trim(value, safe) == "" {
		return value
	}
	return "'" + strings.ReplaceAll(value, "'", `'"'"'`) + "'"
}

// promptAfter clears the connection progress line before the first prompt.
func promptAfter(clear func() error, prompter askpass.Prompter) askpass.Prompter {
	if prompter == nil {
		return nil
	}
	return func(ctx context.Context, prompt askpass.Prompt) (string, error) {
		if err := clear(); err != nil {
			return "", err
		}
		return prompter(ctx, prompt)
	}
}
