# emdpcpp

*The name comes from [ncmpcpp](https://github.com/ncmpcpp/ncmpcpp), a project I
really loved and the inspiration for emdpcpp. emdpcpp stands for **Echo Music
Daemon Pretty Cool Penguin Player**, or, if you're in a serious mood, **Echo
Music Daemon Playback Control Power Program**.*

A terminal client for [Echo Music Daemon](https://github.com/rd6260/echo-music-daemon), after ncmpcpp.
It controls the daemon's own playback (no streaming).

```
emdpcpp [-h HOST] [-p PORT] [-t TOKEN]
```

Defaults: `127.0.0.1:6681`. They can be set in `~/.config/emdpcpp/config.toml`:

```toml
host = "192.168.1.10"
port = 6681
token = "…"   # the daemon's auth_token, if it has one
```

For a daemon on the same machine, the port and token are read from
`~/.config/echo-music-daemon/config.json`.

## The Echo music system

This project is one part of a small music system:

| Project | What it does |
| --- | --- |
| [Echo Music Daemon](https://github.com/rd6260/echo-music-daemon) | The daemon: library, playback, streaming, scrobbling and the HTTP API the clients use. |
| [emdpcpp](https://github.com/rd6260/emdpcpp) (this one) | Terminal client, after ncmpcpp. Controls the daemon's playback. |
| [Echo MPD](https://github.com/rd6260/echo_mpd) | Android client: remote control, streaming and offline playback. Also speaks MPD. |
| [songos](https://github.com/rd6260/songos) | TUI for building the library: downloads from YouTube Music, fixes tags, cover art and lyrics, and finds duplicates. |

## Screens

1. **Queue**: Enter plays, Backspace or `d` removes (asking first for the playing track), `K`/`J` (or Shift-↑/↓) move, `c` clears, `C` clears all but the track under the cursor, `Z` shuffles, `o` jumps to the playing track. When the song changes, the cursor moves to it.
2. **Browse**: the library's folders. Enter opens a folder or plays a file, Backspace/`h` goes up, `l` opens, Space adds the file or the whole folder. `o` opens the playing track's folder, centered.
3. **Search**: fill in fields (Enter edits, Del clears), choose where and how to match, then Search. Enter plays a result, Space adds it. `y` searches; `3` again clears the fields and results.
4. **Playlists**: `h`/`l` switch columns. Enter on a playlist replaces the queue with it and plays; Space adds it. In its contents, Enter plays and Space adds.
   - `m`: the playlist's menu (play, shuffle, add to queue, edit rules, rename, delete, new rule-based playlist, new playlist from the queue).
   - `N` new rule-based playlist, `e` edit the rules of one, `S` save the queue as a playlist, `d` delete a playlist (or, in its contents, remove a track; `K`/`J` move one).
   - **Favorites** is always first: it plays and adds like a playlist; `d` in it unfavorites a track.
   - `o` goes to the next playlist that holds the playing track, and to the track in it; press again to cycle.
   - Rule-based playlists are tagged `rules`; the daemon keeps them filled. Their contents header shows the rules.
5. **Clock**: the time in large digits, the date and the lyric line being sung.

### Track info and lyrics

`i` opens everything about the track under the cursor (or the playing one, where there is no track): tags, format
(codec, bitrate, sample rate, bit depth, channels), size, path, ReplayGain, play count and dates, and its links.

`.` opens its lyrics: embedded in the file, or looked up on lrclib by the daemon. For the playing track, synced lyrics
follow the song: the line being sung is highlighted and kept in the middle, and the page moves on to the next track.
`j`/`k` scroll by hand, `o` goes back to the line being sung.

On either page, Esc (or the same key) closes it, and `i` / `.` switch between them. The player keys keep working.

### Rule editor

The form on the left, the tracks that match on the right (updated as you edit). Enter edits the row under the cursor:
name, all/any of the conditions, each condition's field, operator, value and case sensitivity, the sort order and how many tracks to keep.
`a` adds a condition, `d` removes the one under the cursor, Esc leaves (asking first if something changed). Save creates or updates the playlist.

## Keys everywhere

| Key | |
| --- | --- |
| `1`–`5`, Tab | screens |
| `↑↓` `j k`, PgUp/PgDn, `g`/`G` | move |
| `p` / `s` | play-pause / stop |
| `<` / `>` | previous / next |
| `b` / `f` | seek −5 s / +5 s |
| `←` `→`, `-` `+` | volume down / up |
| `r` `z` `y` `R` | repeat, random, single, consume |
| `a` | add the track (or folder, or playlist) under the cursor to the queue, a new playlist or a playlist |
| `,` | sort the list: pick a key (artist, album artist, album, title, genre, date, filename, length, date added), then its order (A to Z / Z to A, newest / oldest first, shortest / longest first). Each screen remembers its choice across runs (`~/.local/state/emdpcpp/sort.json`) and the menu opens on it. The queue and playlists are reordered on the daemon; the browser and new search results are kept in that order on screen |
| `F` | favorite or unfavorite the track under the cursor (or the playing one); favorites are marked ♥ |
| `i` | everything about the track |
| `.` | lyrics, live for the playing track |
| `/`, `n` | find in the list as you type (Enter keeps the match, Esc goes back), find next |
| `u` | update the library |
| `\` | hide / show the header and the tab list (the progress bar and messages stay) |
| `?` | keys |
| `q` | quit |

The header's flags are `[rzsc]`: repeat, random, single, consume.
