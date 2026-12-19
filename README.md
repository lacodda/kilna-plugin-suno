<p align="center">
  <a href="https://github.com/lacodda/kilna-plugin-suno/actions"><img src="https://img.shields.io/github/actions/workflow/status/lacodda/kilna-plugin-suno/ci.yml?style=flat-square" alt="CI"></a>
  <a href="https://github.com/lacodda/kilna-plugin-suno/releases"><img src="https://img.shields.io/github/v/release/lacodda/kilna-plugin-suno?style=flat-square" alt="Release"></a>
  <a href="https://github.com/lacodda/kilna-plugin-suno/blob/main/LICENSE"><img src="https://img.shields.io/github/license/lacodda/kilna-plugin-suno?style=flat-square" alt="License"></a>
</p>

> Makes a [kilna](https://github.com/lacodda/kilna) song's takes in Suno: its style and lyrics go out, two songs come back to choose from, and the one you keep is downloaded into the song's folder.

kilna holds a song as it is written: its style prompt, its lyrics, how long it should be. This plugin saves you carrying them to suno.com and the files back. It works on your own Suno account, through [Suno's official MCP server](https://api.suno.com/mcp).

[Русская версия](docs/ru/README.md)

## Install

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/lacodda/kilna-plugin-suno/main/tools/install.ps1 | iex
```

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/lacodda/kilna-plugin-suno/main/tools/install.sh | sh
```

The installer puts the plugin in kilna's `plugins` folder. It needs kilna v0.240 or later. `KILNA_PLUGIN_SUNO_VERSION` pins a release, `KILNA_PLUGIN_SUNO_DIR` another folder.

## Using it

1. **Sign in.** In **Settings → Plugins → Suno**, **Sign in to Suno…** opens Suno's own page in your browser. Allow kilna there, once: every space on this machine uses the same account. **Check** says which account it is and what it has left.
2. **Make takes.** On a song's Overview, **Make takes in Suno** sends the latest style and lyrics. A minute or two later two takes wait on the song. The same button is on a trial of an experiment, and under **Plugins…** for several songs at once.
3. **Choose.** Listen to a take on suno.com by its link. **Fetch and keep** downloads the one you want, puts it into the song's folder and makes it the song's finished file. Let the other go; it stays on suno.com.

## What it spends

Every run makes two songs and spends your Suno credits; the run says how many, and kilna sums them over the month. Downloading a song spends one of your plan's downloads, which the button says before you press it. A song that was downloaded before costs nothing again, and with no downloads left nothing is spent: the take stays until they are back.

**A run cut short is not paid for twice.** If kilna was closed, the network went or you pressed Stop, run the same song again: the songs already ordered are picked up. Change the style or the lyrics, and it is a new order.

What Suno would refuse is said before anything is sent: no style prompt, a style over 1,000 characters, lyrics over 5,000.

## Settings

| Setting | What it does |
| --- | --- |
| Model | A model your plan holds: `v6`, `v6-wild`, `v6.1`, `v6.1-wild`, `v6-mini`. Empty: your plan's own. |
| Max Mode | Keeps a long song consistent, for a multiple of the credits. Off by default. |
| Instrumental | When there are no lyrics, always, or never. An instrumental's lyrics are not sent. |
| Voice | As the style says, female or male. |
| Weirdness, Style influence, Variety | Suno's sliders. Left alone, they are Suno's own. |
| Steer away from | Styles and instruments no song should have. |
| Suno workspace | Where new songs are filed; made when it is not there. |
| Download as | MP3, or WAV on a plan that has it. |
| Style role, Lyrics role | Which of the work's versions hold the two. Several roles may be named: the first with a text is sent. |
| Length field | The work's field with the length: `3:45`, or seconds. Suno aims at it, six minutes at most. |

Settings belong to a space, so each channel can have its own model and workspace.

On a trial, the trial's text is the style, sung with the lyrics of the song it reworks. When the trial reworks lyrics, it is the other way round.

## Your account

The plugin never sees your password. Suno gives it a token you can withdraw, kept in the plugin's own folder on this machine and never in a space or its backups. It asks to make songs on your credits, read and file them, and download them. The token goes to Suno alone.

## Building

```sh
cargo build --release
```

Put `kilna-plugin-suno` into kilna's `plugins` folder, or anywhere on `PATH`. How a plugin talks to kilna is in [Writing a plugin](https://lacodda.github.io/kilna/guides/writing-a-plugin/).

## License

[MIT](LICENSE)
