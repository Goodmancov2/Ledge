# Ledge

A black dock for the top of the Mac screen, as a notch or a floating pill.

![Ledge open on its Home page](docs/home.png)

## Demo

**[Try Ledge in your browser](https://goodmancov2.github.io/Ledge/)**. It is the app's own interface with made-up music and files.

## Features

**Home** shows only what matters now: music, running timers, your next events and anything you just copied. When there is nothing, it shows the time and date, and a small Weather if you have that plugin.

**Shelf** holds files for you. Drag them to the top, then drag them out where you need them: a folder, a message, or the timeline of a video or music app.

![Shelf](docs/shelf.png)

**Clipboard** keeps text, images and files, with search and pins. It skips anything a password manager marks as private. Drag an item out of the list to drop it in another app.

![Clipboard](docs/clipboard.png)

**Timers** covers timers, alarms and Pomodoro.

![Timers](docs/timers.png)

**Controls** has keep awake, dark mode, screenshot, colour picker, display off and volume.

![Controls](docs/controls.png)

**Ableton Live** gets a tab of its own while it is open, with play, record, loop, tempo and undo. The shelf can hold MIDI and audio clips from Live, several at once, and instruments and effects.

![Ableton Live](docs/live.png)

**Notch or pill**, any width and height, wherever you want it.

![Pill](docs/pill.png)

![Adjusting the size and position](docs/adjust.png)

**Plugins** add more tabs. [Weather and Evnia Lights](https://github.com/Goodmancov2/Ledge-Plugins) are the first, and you can [make your own](https://github.com/Goodmancov2/Ledge-Plugins/blob/main/MAKING-PLUGINS.md).

![Weather](docs/weather.png)

**Several screens** can each have their own dock. **Rounded screen corners** can be drawn over every app.

![Settings](docs/settings.png)

## Installation

You need an Apple silicon Mac with macOS 14 or later.

1. **[Download Ledge.dmg](https://github.com/Goodmancov2/Ledge/releases/latest/download/Ledge.dmg)** and open it.
2. Drag Ledge onto Applications.
3. Open Ledge from your Applications folder. macOS stops it the first time, because the app isn't notarised by Apple. To allow it, go to System Settings > Privacy & Security and choose Open Anyway.

## Usage

- **Open it:** move the pointer to the notch, or press Control-Option-D.
- **Close it:** move away, press Esc, or click **–**. The pin keeps it open.
- **Move it for now:** hold the notch until it pulses, then drag it anywhere. A pill can be dragged straight away. It goes home when you stop using it, or when you click the home button.
- **Move it for good:** choose Settings > Home position and size > Adjust. Drag it to move it, or pull an edge to resize it. **Reset** puts it back.
- **Use more screens:** turn on each one in Settings, and choose which is the main one.
- **Add a plugin:** open Settings, choose Plugins at the top, then Get. It shows which websites the plugin can contact.
- **Use other plugin repositories:** open Settings > Security. Nobody checks these plugins, so they start without internet access.
- **Try beta plugins:** open Settings > Plugins and turn on Show beta plugins. These are marked as untested.
- **Connect Ableton Live:** open Settings and choose Set up next to Connect to Ableton Live. Then, in Live's settings under Tempo & MIDI, choose Ledge as a Control Surface.
- **Hold a clip:** drag it from Live to the notch, or select it and choose Hold clip in the Live tab. MIDI clips are kept as MIDI files, audio clips as their sample.
- **Hold clips that are side by side:** in the Arrangement, select them, press Command-L, then drag them. They become one MIDI file per track, with the gaps kept.
- **Hold an instrument or effect:** choose Allow in Settings first, then drag it by its title. macOS asks for this again after each Ledge update.
- **Update:** a dot on the settings button means a new version is ready. Open Settings and choose Update and reopen.
- **Keys while open:** number keys switch pages, / searches the clipboard, arrows and Return pick a clip, Space plays or pauses.

Moving a file off the shelf follows Finder's rules: dropping it on the same disk moves it.
