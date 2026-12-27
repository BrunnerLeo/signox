# Architecture

```
 Browser ──── management API ────┐
                                 ├── signox-server ── SQLite (WAL)
 Player ──── device API ─────────┘        └────────── media/<sha256>
   ├─ core (JVM): schedule, cache, sync, pairing
   └─ app (Android): Media3, one activity
```

| Path | Content |
| --- | --- |
| `crates/signox-core` | Scheduling rules, the reference implementation |
| `crates/signox-server` | CMS: HTTP, database, media, backup |
| `web` | Dashboard: TypeScript, Preact, Vite |
| `android/core` | Player logic without Android dependencies |
| `android/app` | Activity, playback, boot receiver |
| `testdata` | Scheduling vectors and media used by all test suites |

## Decisions

**One process.** The CMS serves the API, dashboard and media and can terminate
TLS. A separate database, web server or message broker would add memory and
failure modes without a benefit at this scale.

**SQLite behind one connection.** Statements take microseconds to a few
milliseconds. A mutex on the blocking pool replaces a connection pool. WAL
allows backups during operation; `synchronous=FULL` makes a confirmed change
survive a power failure.

**Dashboard writes recheck the session** under the database lock after
receiving a body or running a long conversion. Removing an account cascades
to its sessions. The same lock orders entries in the recent activity view.
Only the actor, time, a fixed action label and an optional numeric ID are
recorded. A trigger bounds the history at 500 entries.

The dashboard waits for an outstanding poll before issuing another. A
30-second deadline covers the headers and body of each API read. On a
timeout it labels the last known data as stale and can retry on the next
tick. Writes do not use that deadline. The settings editor uses the revision
in the successful write response, so a separate refresh cannot lose it.

**Media are named by their SHA-256** on the server and on the player. The name
proves the content, cannot contain a path, and makes duplicates visible. The
content behind a media id never changes, so caches never go stale.

**Files are checked by Signox itself.** The CMS limits how many MP4 boxes,
PNG chunks and WebM elements it scans. It checks declared lengths, the video
track codec and the presence of media data. The WebM reader follows the
[Matroska element definitions](https://www.matroska.org/technical/elements.html)
and accepts VP8, VP9 and AV1. These checks catch common truncations. They
cannot guarantee that a specific device will decode every frame. The browser
supplies thumbnails. With optional FFmpeg, `convert.rs` can convert other
formats and the result must pass the same checks.

**Alerts leave through one webhook.** A small HTTP client posts JSON to an
address of the administrator. E-mail would need SMTP, credentials and a
template; chat services and ntfy accept a webhook and can forward.

**The players update themselves, Android checks the signature.** The CMS only
stores one APK and names its hash in each eligible manifest. Both the
manifest and the download use the same display restriction. For a test
rollout the administrator can widen the offer only after that display reports
the exact build. Promotion reuses the file and wakes waiting players. The
player downloads it like
media, into its own directory, and hands it to the package installer. Nothing
in Signox decides whether a build is genuine: that is the signature check of
Android against the installed app.

**Groups are resolved on the server.** A manifest lists the schedules that
apply to its display, whether by name, by group or to all. The player knows
nothing about groups, so installed players need no update for them.

**The player's secret becomes its credential.** The CMS creates a random
secret and a short code for a pairing request. Only the player knows the
secret; the administrator enters the code. On acceptance the hash of the secret
moves to the display. The player saves the pending credential in app-private
storage before showing a code. After a restart it asks about that same code
and recovers an approval even if the original response never arrived. On
revocation it clears the manifests, cached media, APK and unsent events.

**Long polling with ETags.** The player asks for its manifest with the revision
it has. The CMS answers when something changes, or after 50 seconds with 304.
Updates arrive within milliseconds, an idle display costs one small request per
minute, and any proxy can handle it, unlike WebSockets.

**A manifest is complete.** It contains the playlists, schedules, settings and
media list for one display, so the player needs nothing else to run on its own.
It also defines what the display may download.
New responses and pending updates with duplicate media or playlist IDs,
missing files in the manifest or missing referenced playlists are rejected
before activation. The player can still recover usable items from an older
active cache and ignores schedules it cannot understand.

**Schedules in local time, evaluated on the display.** Rules are wall-clock
times in the display's timezone. Each evaluation yields the playlist and the
moment of the next change. DST gaps shift times forward; repeated hours use the
first occurrence. If the clock change erases a whole weekly slot, both
schedulers look ahead one more week for the next valid start. An explicit
last day still applies.

**The scheduler exists twice, in Rust and Kotlin.** The CMS needs it for the
timeline and for monitoring, the player for playback. Sharing Rust through JNI
would add native libraries for up to four ABIs, the NDK, and a second kind of
crash to the player, to save about 150 lines. Instead, both implementations run
the same 627 test vectors. There are 27 hand-written cases, 400 within three
hours of actual 2026 clock changes in five zones, and 200 around New Year
or leap day. The generated cases vary defaults and unavailable playlists.

The preview processes start and end times in order and keeps active windows
sorted by the same priority, start time and ID used at playback. Each
preview parses each rule and checks its playlist once. Five-day batches
bound memory during a month-long preview. Tests compare this optimization
with repeated, independent playback decisions over 31 days for hand-written
cases and 11 days for generated cases, including cross-batch transitions.

**No Android framework beyond Media3.** HTTP, JSON, TLS and views come from the
platform. The player has one activity and two background threads. This keeps the
APK small and idle work near zero.

**The player core is a plain JVM module.** Its tests run against the real server
binary, with connections that break, without an emulator.

## Player behaviour

The Android app compiles the Kotlin sources in `core/src/main/kotlin` against
the platform SDK so app lint checks the same API 26 minimum for every player
file. The separate JVM module exercises those same sources against a real CMS
without requiring an emulator.

**Synchronisation.** New content is stored as *pending* next to the *active*
content. Files are downloaded one after the other into `<sha256>.part`, resumed
with range requests, hashed while they arrive, flushed and then renamed. Only
when every file is present does pending replace active, through an atomic
rename. Until then the old content plays, also across restarts. Unused files are
deleted afterwards, except those still open in the player. Before a replacement
goes live, reused files are hashed again if their modification time changed or
the player process has restarted. A short in-memory record of verified files
avoids reading the entire library on each retry. A transient read failure
stops activation and leaves the file in place. Cache cleanup and the final
download rename run under the same lock on background workers. The writer
releases that lock for network reads and file hashing so a slow transfer or
large disk read cannot stall recovery of another clip. A verification applies
only to the same file generation. Cleanup can cancel the writer before it
publishes a discarded file.

This is deliberately all-or-nothing. If one new file cannot be stored, the
display stays with its old content and reports why.

**Revocation.** Once the CMS confirms that the credential was revoked, the
player stops playback and clears its cached content. If storage cannot yet
save the unpaired connection, the player shows a warning and retries that
local write even while offline. The retry survives an activity restart in
the same process. No further sync or status report needs the revoked token.
A disconnected player cannot learn about a new revocation until it reaches
the CMS.

**Changing servers.** Saving a replacement connection must succeed before
the player discards its old program, sync errors, progress and unsent
events. A fresh connection has neither a token nor a pending offer. If the
process ends after saving it, startup completes cleanup before the next
pairing. File checks and position saves carry a pairing number so work
that finishes after a reset cannot update another display's state.
The same ordering applies to a manual disconnect. If removing a credential
fails, the operator can retry from the menu. Startup distinguishes a removed
credential from an unreadable one. In the latter case the old program stays
on disk and cannot play until the credential is readable again.

**Playback.** ExoPlayer loops the current playlist and prepares the next clip
in advance. A `SurfaceView` lets the display show decoded frames directly.
Rotated displays use a `TextureView`. When the first clip is a video, the
player waits for Media3 to report a usable surface before starting the
decoder. This avoids switching from a placeholder to the actual display
during an offline restart. A change between surface types stops the decoder
and resumes the same item and position on the new surface. The player
reports idle while waiting and invokes normal clip recovery after 15 seconds
without a usable surface. Images can start immediately. Changes elsewhere
in the schedule leave the current playlist playing.

**Errors.** A clip that fails is checked against its hash. A damaged file is
deleted and downloaded again; an intact one is retried once and then left out
for ten minutes. A watchdog treats playback without progress for 15 seconds as
an error. If nothing of a playlist is playable, the next lower schedule or the
default playlist takes over.

**Restart.** The position is stored every 30 seconds and when the app closes.
After a managed crash the app requests a restart with an immutable, one-shot
alarm targeting its activity. On API 35 and later it explicitly opts in to
that background launch. Android can still prevent or delay it. For ten
minutes the player skips files that were on screen at a fatal crash, across
process restarts. On API 30 and later it also uses Android's last process
exit report to identify native decoder crashes when the OS recorded the
media ID. This is best effort. A native crash can bypass the restart alarm,
and an unrelated crash can temporarily skip a working clip. If nothing else
could play, the clip is skipped only after a second crash.

**Losing access.** The code `device_revoked` makes the player delete its
content and credential and show a new pairing code. Other errors, including a
401 from something between player and CMS, never have that effect.

## Resolution of overlaps

1. Highest priority
2. The window that opened most recently
3. The highest schedule id
4. Without an open window: the display's default playlist, else the global one

Playlists without a playable file are skipped at every step.
