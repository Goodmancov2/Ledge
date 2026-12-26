# Changelog

## 0.7.1

- The Small and Large sizes are sharp. Text and icons are drawn at that size instead of being stretched
- Icons at the top no longer jump when you go to the last tab, or when a plugin is added or updated
- A refresh button in Settings > Plugins looks for new plugins and updates

## 0.7.0

- When nothing else is going on, Home shows the time and date, and a small Weather if you have that plugin. Click it for the whole forecast
- Plugins can set the lights on a Philips Evnia 32M2N8900, for the new Evnia Lights plugin. They can follow the artwork of each song, with a fade between them, and stay in step with the separate Evnia Lights app. Only official plugins may, and Settings says so before you get one

## 0.6.3

- The time bar can be dragged: it grows under the pointer, shows the time you are at, and moves playback when you let go
- Buttons to go back or forward 10 seconds, when the player says how long the track is. The arrow keys do the same
- A waiting update shows at both the top and the bottom of Settings

## 0.6.2

- Every plugin now says the oldest and newest Ledge it works with. Ledge won't install or run one outside that range, and Settings says why
- A plugin that no longer fits keeps its data and comes back once it is updated

## 0.6.1

- Rounded screen corners stay in place while an app enters or leaves full screen

## 0.6.0

- Security section in Settings, where you can allow plugins from other GitHub repositories. It is off until you confirm
- Unverified plugins get less: no internet until you allow it for each one, the keyboard only after a click, no links, and a notice above them that they can't cover
- Update checks no longer fail in the minutes after a release

## 0.5.1

- Settings has two pages with a switch at the top: Settings and Plugins
- The plugins page finds what is available by itself

## 0.5.0

- Plugins: extra tabs you add in Settings. Official, signed ones only, starting with Weather
- Each plugin is sealed off. It can only contact the websites shown before you install it, and never sees your clipboard, files or calendar
- Nothing of a plugin runs while the dock is closed
- The tabs scroll sideways when there are more than fit

## 0.4.0

- Updates from GitHub: Ledge looks once a day and installs only when you say so. It refuses anything that isn't signed by its maker
- Fixed a bar that flashed across the clipboard while it opened

## 0.3.0

- Notch and pill now flow into each other
- Adjust mode: drag the dock to move it, pull an edge to resize it, or reset it
- Hold the notch until it pulses, then carry it anywhere. A pill can be dragged straight away. It returns home when unused, or with the new home button
- A dock on each screen you choose, with one set as the main screen
- Minimise button next to the pin
- Optional rounded black screen corners over every app
- The edge now rises softly where the pointer enters, in place of the ripple
- Rounder controls and more fluid menus
- Mac installer and app icon
- Live demo
- Licence: free to use, change and share, but not to sell

## 0.2.0

- Home page that shows only what matters now: music, running timers, the next events, fresh copies and shelf files
- Calendar events can be hidden from Ledge. Your calendar is never changed, and Settings can bring them back
- Pomodoro timer with adjustable focus, break and long break lengths
- Larger clipboard view with filters and a preview pane
- The shape is now a vector animated by Core Animation at up to 240 Hz, with a subtle ripple when the pointer enters
- New transitions between views, and artwork that moves between the closed and open dock
- Fixed a faint line along the top edge of the screen

## 0.1.0

- First version: now playing, shelf, clipboard, timers, controls and settings
