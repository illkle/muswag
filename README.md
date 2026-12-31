# muswag

Music app for navidrome and other opensubsonic clients.

Core principles:

- sync based: stores local copy of metadata in sqlite. instant navigation always and fuzzy search that updates as you type.
- mpv backend: a stable player core with wide format support.
- UI patterns familiar to spotify users.

Implementation details:

- Alpha state, I will change stuff and might break something.
- Vibecoded
- I use and personally test against navidrome. Agents did a few passes on gonic and LMS but they might be less stable.
- I primarily test Mac and occasionally Windows, did not test Linux at all.

[Downloads](https://github.com/illkle/muswag/releases) · [Setup, shortcuts and development](docs/guide.md)
