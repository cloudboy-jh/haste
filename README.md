![Haste wordmark and holographic hare](assets/haste-readme-banner.jpeg)

# Haste

**Control your computer with your voice.** Speech stays on the device you’re speaking into—Windows, macOS, or a paired iPhone.

| Platform | What you get |
| --- | --- |
| **Windows & macOS** | Dictate into any field, run local commands, or send background agent work while you keep typing. |
| **[iPhone remote](docs/haste-remote-ios.md)** | Mic and touch controls for one Mac on the same network—playback, window layout, dictation, and more. |

![Haste Remote on iPhone Duo with Calendar split on the paired Mac](assets/haste-remote.svg)

## Quick start

1. Download the latest [GitHub Release](https://github.com/cloudboy-jh/haste/releases/latest) (Windows x64 or Apple silicon Mac). Grant microphone access and macOS Accessibility when prompted.
2. Hold **Left Alt** (**Left Option** on Mac), speak, and release—or click the Mercury pill to listen without the keyboard. **Ctrl+Alt+K** cancels on desktop.
3. Try **“Haste, what can you do?”** In a text field, plain speech types; say **“Haste, …”** anywhere to run a command.

Step-by-step install, voice routing, privacy, and media controls: **[Getting started](docs/getting-started.md)**. [Pair Brave or Chrome](docs/browser-setup.md) for tabs and Grok/ChatGPT chat commands.

## Roadmap

![0.2.2: Dictation and commands. 0.3.0: Activity and Machines. 0.4.0: Lock Screen widgets and alerts.](assets/haste-roadmap.svg)

[Activity and Machines: design, mockups and engineering plan](docs/activity.md) · [Release checklist](docs/next-steps.md#iphone-remote)

## Development

```sh
cargo dev              # Haste Dev with hot reload
cargo dev --settings   # Start with Settings open
cargo dev --stop       # Stop this checkout’s dev instance
```

In Haste Dev, hold **Option+Command** on Mac or **Ctrl+Shift+Space** on Windows to give a command while editing. The [wake word is optional](docs/getting-started.md#voice-and-the-pill).

Contributor commands, layout, and verify steps: **[AGENTS.md](AGENTS.md)**.

## Documentation

| | |
| --- | --- |
| [Getting started](docs/getting-started.md) | Install, voice modes, privacy |
| [Browser setup](docs/browser-setup.md) | Brave/Chrome, Haste Tabs, website chat |
| [Haste for iPhone](docs/haste-remote-ios.md) | Pairing, permissions, Simulator |
| [Control layer](docs/control-layer-plan.md) | Background-only automation contract |
| [Decision triage queue](docs/decision-triage-queue.md) | Pill **Needs you** / **In progress** / **Done** queue (planned) |
| [Roadmap](docs/next-steps.md) | iPhone remote, Compi checks, desktop follow-ons |
| [Release runbook](docs/release-runbook.md) | Tags, notarization, publish |
| [Product spec](spec.md) | Source of truth |
