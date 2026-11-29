# Song Stream API

A rhythm game can play songs that live on a music server. For each song the game needs the audio and the time of every beat. The Song Stream API is a small HTTP API for asking a server for both.

Any music server can implement it, and nothing in the API is specific to one server or one game. DeadSync would be the first client.

## How it fits together

```mermaid
flowchart LR
    subgraph servers["Song servers (anything that implements the API)"]
        home["A home music server<br/>your own music files"]
        other["Any other server<br/>Navidrome, Plex, a folder of song packs"]
    end

    subgraph deadsync["DeadSync"]
        client["Song Stream client"]
        charts["Step chart maker<br/>beats in, steps out"]
        store["Audio kept in memory"]
        game["Game"]
    end

    home -- "HTTP: song list, beats, audio" --> client
    other -- "HTTP: song list, beats, audio" --> client
    client -- "beat times" --> charts
    client -- "audio" --> store
    charts -- "steps" --> game
    store -- "audio" --> game
```

A server knows music. It has the audio, and it knows where the beats are, whether a person marked them or a beat tracker found them. It knows nothing about step charts.

The game knows step charts. It turns beat times into steps. Every server gets the same chart rules, and a new server never has to write charts.

## What happens when you play a song

```mermaid
sequenceDiagram
    participant G as DeadSync
    participant S as Song server

    G->>S: GET /v1/info
    S-->>G: name, API version, what the server supports
    G->>S: GET /v1/songs?include=timing
    S-->>G: songs with their beat times and audio length
    Note over G: makes step charts from the beat times<br/>and shows the songs in the song wheel
    Note over G: player picks a song and presses Start
    G->>S: GET /v1/songs/{id}/audio?revision=R&purpose=play
    S-->>G: WAV audio
    Note over G: the whole song downloads before it starts,<br/>so a slow network can't break the timing
```

## The endpoints

Every request sends `Authorization: Bearer <token>`. The server decides how a user gets a token. A server might use a pairing code, or an API key from its settings page. The game only stores a server URL and a token.

| Method and path | Returns |
| --- | --- |
| `GET /v1/info` | The server's name, the API version, and what it supports. |
| `GET /v1/songs` | The songs the server can play now, a page at a time. |
| `GET /v1/songs/{id}` | One song with its beat times. |
| `GET /v1/songs/{id}/audio` | The song's audio as WAV. |
| `GET /v1/songs/{id}/charts/{chart_id}` | Optional. A hand-made step chart for this recording. |

Clients ignore JSON fields they don't know. They treat an unknown `preview` value as `none` and an unknown section label as a plain section. This lets servers add fields without breaking older clients.

### `GET /v1/info`

```json
{
  "api_version": 1,
  "name": "Home music server",
  "capabilities": { "charts": false, "previews": true, "range_requests": true, "max_page_size": 500 }
}
```

### `GET /v1/songs`

These are the query parameters.

- `cursor` comes from the previous page.
- `limit` defaults to 200 and is capped at `max_page_size`.
- `include=timing` adds each song's `timing` and `charts`, so the client doesn't need one request per song.

Songs come back sorted by `id`. The `ETag` on the first page covers the whole list. When the client sends it back as `If-None-Match`, the server answers `304 Not Modified` if nothing in the list changed. A cursor stays valid while the list is unchanged. If the list changes mid-paging, the server answers `410 Gone` and the client starts again.

A server lists only songs it can play now. A song whose beats are still being worked out stays off the list until they are ready.

```json
{
  "songs": [
    {
      "id": "lib-00412",
      "revision": "b3f9a1c2",
      "title": "Example Song",
      "artist": "Example Artist",
      "album": "Example Album",
      "groups": ["Example Album", "Workout mix"],
      "isrc": "USXXX2400001",
      "audio": { "sample_rate": 44100, "frames": 12934221 },
      "duration_seconds": 293.2930,
      "preview": "available",
      "preview_start": 61.5,
      "preview_length": 15.0
    }
  ],
  "next_cursor": null
}
```

The song fields:

- `id` is up to 128 letters, digits, `.`, `_` or `-`. The server picks it.
- `revision` names one exact version of the song. Two requests with the same revision get the same audio samples and the same beat times. If either changes, the revision changes. A hash of the served audio and the timing works well.
- `audio` is the exact length of the WAV that `/audio` returns: the sample rate (44100 or 48000) and the number of frames, where one frame is one stereo sample. `duration_seconds` is `frames / sample_rate`, given for convenience.
- `groups` is optional. A song can be in several, such as its album and a playlist. DeadSync shows each group as a pack.
- `preview` says whether the game may fetch a short clip while the player scrolls:
  - `available` means yes.
  - `after_play` means only once this token has downloaded the full song at this revision. A server uses it when every fetch from its source costs something.
  - `none` means never.
- `preview_start` and `preview_length` are optional. They give a good spot for the clip, in seconds.
- `album` and `isrc` are optional.

### `GET /v1/songs/{id}`

This returns the song fields above plus `timing` and `charts`. It supports `ETag` and `If-None-Match`, and the ETag is the revision.

```json
{
  "id": "lib-00412",
  "revision": "b3f9a1c2",
  "title": "Example Song",
  "artist": "Example Artist",
  "audio": { "sample_rate": 44100, "frames": 12934221 },
  "duration_seconds": 293.2930,
  "preview": "available",
  "timing": {
    "beats": [-0.820, 0.412, 1.644, 2.876, 4.108],
    "downbeats": [0.412, 4.108],
    "downbeat_confidence": 0.9,
    "sections": [
      { "start": 0.0, "end": 21.3, "label": "intro" },
      { "start": 21.3, "end": 63.9, "label": "verse" }
    ]
  },
  "charts": [
    { "id": "single-hard", "format": "ssc", "steps_type": "dance-single", "difficulty": "Hard", "meter": 9 }
  ]
}
```

These are the timing rules. A server that breaks one fails the conformance check.

1. Every time is in seconds, measured from the first frame of the audio that `/audio` returns for this revision. A server that analyzed a different copy of the song shifts the times to match the copy it serves.
2. Times are where the beat actually sounds. A server built from song packs that were synced with the +9 ms offset common in ITG packs takes that offset out.
3. `beats` lists every beat, with times strictly increasing. A song with a steady tempo still lists every beat. Tempo changes, swing and live drift need no special fields. Beats may fall before 0 or after the end of the audio. The client ignores the ones it can't use.
4. `downbeats` is optional. Leaving it out means the server doesn't know where the bars start. When present, it lists the first beat of each bar, and each one also appears in `beats`. `downbeat_confidence` is optional, from 0 to 1.
5. `sections` is optional. A `label` is free text. Clients understand `intro`, `verse`, `chorus`, `bridge`, `break` and `outro`, and treat anything else as a plain section.
6. `charts` is optional. Most servers send none, and the game makes its own.

A five-minute song at 120 beats per minute has 600 beats, about 6 KB of JSON.

### `GET /v1/songs/{id}/audio`

These are the query parameters.

- `revision` is required. A missing one is `400`. A stale one is `409`.
- `purpose` is `play` or `preview`. Leaving it out means `play`.
- `start` and `length` are in seconds, and are used only with `preview`.

The body is a WAV file with a plain 44-byte header (`WAVE_FORMAT_PCM`, 16-bit, stereo), sent with a `Content-Length`. A server converts mono, other sample rates and other bit depths before sending, and the timing rules apply to the converted audio. MP3 is never sent. Two MP3 decoders can disagree about where a song starts by about 26 ms, which is enough to put every beat off.

- **Play.** The body is the whole song: exactly `audio.frames` frames. The response carries `ETag: "<revision>"`. If `range_requests` is true, the server also accepts byte `Range` requests.
- **Preview.** The body is a short clip. A `Song-Stream-Start-Frame` header gives the frame where the clip begins, so the client can place it exactly. `Range` doesn't apply to previews.

A `play` request may take a while if the server has to fetch the song from its source first. Clients wait up to 120 seconds. If the server needs longer, it answers `503` with `Retry-After`.

### `GET /v1/songs/{id}/charts/{chart_id}`

This endpoint is optional and offered only when `capabilities.charts` is true. It returns one step chart as a single-chart `.ssc` file. The chart's timing follows the same rules as the beat times. Its `#OFFSET` is on the served audio's timeline, and it carries no ITG +9 ms offset.

### Errors

Every error body has the same shape:

```json
{ "error": "revision_changed", "message": "This song was re-analyzed. Fetch it again." }
```

| Status | `error` | Meaning |
| --- | --- | --- |
| `400` | `bad_request` | A required parameter is missing or invalid. |
| `401` | `unauthorized` | The token is missing or wrong. |
| `403` | `preview_not_allowed` | A preview was asked for a song whose `preview` doesn't allow it right now. |
| `404` | `not_found` | The song or chart doesn't exist. |
| `409` | `revision_changed` | The revision is stale. Fetch the song again. |
| `410` | `cursor_expired` | The song list changed while paging. Start again. |
| `416` | `range_not_satisfiable` | The byte range is outside the audio. |
| `429` | `source_rate_limited` | The server's own source is limiting it. `Retry-After` says when to try again. |
| `503` | `source_unavailable` | The server can't reach its source, or is still preparing the song. `Retry-After` is included. |

## Implementing a server

A server needs these:
- a list of songs
- beat times for each song
- a way to decode each song to WAV
- a way to hand out tokens

A beat tracker such as Beat This! or madmom produces beat and downbeat times directly. A server built from StepMania packs can work out beat times from each chart's tempo changes, stops and offset. It drops beats skipped by warps, and it can offer the charts themselves through `/charts`.

The `song-stream-check` tool tests a server against this document. It checks:
- the JSON shapes
- the timing rules
- the WAV header and frame count
- `Range` handling, when the server offers it
- the revision, preview and error rules

```sh
song-stream-check https://music.example.com "$TOKEN"
```

## How DeadSync uses it

DeadSync has one client, and it works with every server. You add a server by putting its URL and token in the config file.

1. When the game starts, the client fetches each server's song list with timing. It fetches again only when a song's revision changes. Each song becomes a normal song folder, holding a step chart made from the beat times. The audio file in that folder is a small placeholder that points at the server. The song wheel, scores and packs then work the same as for songs on disk.
2. When the player presses Start, the client downloads the whole song into memory. The song begins when the download finishes. If the server can't be reached, the game shows an error instead of starting.
3. Audio is never written to disk. This keeps the client usable with servers whose sources forbid saving audio.
4. Songs from a server don't submit scores to online leaderboards, because their audio isn't the audio those leaderboards were made with.

## Not in version 1

- **Compressed audio such as FLAC.** It would make downloads about 4 times smaller. WAV avoids decoders disagreeing about where the song starts.
- **Playing while downloading.** The game would start sooner, but a network stall mid-song would throw the timing off.
- **Searching the server's catalog.** The song list is what the server chooses to offer.
