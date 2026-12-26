# Ledge

A black dock at the top of the Mac screen, written in Rust on AppKit. It looks like a notch by default, or a pill that floats just below the top edge.

![The open dock, showing music, a Pomodoro and two calendar events](docs/home.png)

- **Home:** only what matters now. Music, running timers, the next events, something you just copied. Hide an event here and it stays in your calendar
- **Shelf:** drag files to the top to hold them, drag them back out later. It remembers where files are and makes no copies. Dropping them elsewhere follows Finder's rules, so a drop on the same disk moves the file
- **Clipboard:** text, images and files with search and pins. The handle at the bottom opens a larger list with previews. Skips entries password managers mark as private. Only pinned text is saved to disk
- **Timers:** timers, alarms, daily alarms and Pomodoro
- **Controls:** keep awake, dark mode, screenshot to clipboard, colour picker, display off, volume, CPU and memory

## Build

Needs macOS 14 or later and Rust.

    ./bundle.sh        # dist/Ledge.app and dist/ledge_v<version>.zip
    cargo test

The app is signed ad hoc, not notarised, so macOS will warn about a copy downloaded from elsewhere.

## Keys

Control-Option-D opens and closes it. Then: 1 to 5 switch tabs, / searches the clipboard, arrows and Return pick a clip, Space plays or pauses, Esc closes.

## How it stays smooth

The window never moves or resizes. The black shape is a vector mask whose outlines are worked out ahead of time, and Core Animation plays them in the render server, so a busy app can't make it stutter. WebKit draws only the text and controls inside.

## Good to know

- Alarms ring only while Ledge is running and the Mac is awake. One missed during sleep rings on wake.
- Now-playing uses Apple's private MediaRemote framework through `osascript`, so a macOS update could break it. Lifting WebKit's 60 fps limit also uses a private setting, and is skipped if it is missing.
- State is in `~/Library/Application Support/Ledge/state.json`.

Interface checked against [unslop](https://github.com/heydamir/unslop) by Damir Sokolovsky.
