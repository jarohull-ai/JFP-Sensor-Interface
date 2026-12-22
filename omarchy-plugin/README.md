# Omarchy Bar Plugin (`jarohull.jfp-sensor`)

Native Omarchy shell bar widget for `jfp-sensor` — displays live camera/gesture sensor status, highlights the bar icon for 2 seconds whenever one of the 13 signed gestures fires, and opens a `PopupCard` with status details, recent verified events, and quick controls.

## Features

- **Bar icon** (`md-eye` / `md-eye_off`): dimmed when stopped, normal when running, accented (`active: true`) for 2 s on any verified gesture (`wave`, `cover_lens`, `open_palm`, `closed_fist`, `thumbs_up`, `thumbs_down`, `pointing_up`, `victory`, `finger_gun`, `swipe_left`, `swipe_right`, `move_up`, `move_down`).
- **Right-click**: quick `jfp-sensor start` / `jfp-sensor stop` toggle.
- **Left-click**: opens `PopupCard` showing:
  - Live `jfp-sensor status --json` (`ON/OFF`, `camera_id`, `detector`, `hands_enabled`, `actions_enabled` / rule count, short `key_id`),
  - Last 5 verified atoms from `jfp-sensor sense --seconds 30 --format json` (label, event, confidence, timestamp),
  - Controls: **Start / Stop**, **Hands ON/OFF**, **Actions ON/OFF**, and **Edit `config.toml`** (runs `jfp-sensor init-config --profile desk-demo` first if `config.toml` does not exist yet).
- Follows Omarchy themes, motion settings (`Style.duration`), and live `en` / `pl` translations (`Commons.Translations`).

## Install & Enable on the Bar

Make sure `jfp-sensor` is installed in `$PATH` (`~/.local/bin` or `/usr/local/bin`), then symlink or copy the plugin folder into `~/.config/omarchy/plugins/`:

```bash
mkdir -p ~/.config/omarchy/plugins
ln -sfn "$(pwd)/omarchy-plugin/jarohull.jfp-sensor" ~/.config/omarchy/plugins/jarohull.jfp-sensor
```

Validate, preview, and place the widget on the bar:

```bash
omarchy plugin validate ~/.config/omarchy/plugins/jarohull.jfp-sensor
omarchy agent look plugin ~/.config/omarchy/plugins/jarohull.jfp-sensor
omarchy bar put jarohull.jfp-sensor --section right
```

To remove it from the bar later:

```bash
omarchy bar remove jarohull.jfp-sensor
```
