# Security

## Protections

| Area | Measure |
| --- | --- |
| Passwords | Argon2id (19 MiB, 2 passes); at most two calculations at a time; the same work for unknown usernames |
| First start | Needs the setup code from the log or a configured password, so nobody else can claim a new installation |
| Sessions | 256-bit random tokens, stored as SHA-256; `HttpOnly`, `SameSite=Strict`, with HTTPS `Secure` and `__Host-`; end after 7 days without use or 30 days; a password change ends the others |
| Cross-site requests | `SameSite=Strict` and a required header that other origins cannot send |
| Devices | One 256-bit credential per display, stored as SHA-256, revocable at any time, also ends waiting requests |
| Isolation | Devices reach only the device API and only the media in their own manifest; sessions and device credentials are not interchangeable |
| Uploads | Recognised by content, structure checked, limits for size, pixels and free space; served with a fixed type and `nosniff` |
| Paths | Files are named by hash or number, never by user input; the player accepts only valid hashes from the server |
| Rate limits | Password endpoints, pairing requests and polling, per address (IPv6 per /64) |
| Browser | Strict Content Security Policy without inline code or foreign origins, no framing |
| Browser cache | Full media needs authorization before reuse. Thumbnail and APK responses use `no-store`. |
| TLS | rustls with TLS 1.2 and 1.3 in the server, or a reverse proxy; the player checks certificates or pins one confirmed fingerprint |
| Redirects | The player never follows them, so a credential cannot reach another host |
| Player crashes | Signox records the exception type and code location. It omits free-form exception messages and causes. Older crash files and queued crash reports produce a generic event. |
| Container | Empty base image, user 10001, read-only file system, no capabilities, memory limit |
| Secrets | From the environment or a file, never in the repository; backups contain no sessions |
| Menu of the player | Optional PIN from the CMS, five attempts per minute |
| App updates | The CMS checks the ZIP directory and local headers for a manifest and executable code without extracting files. The player verifies the SHA-256, package name and version. Android checks the signature against the installed app. |
| Webhook | Address must be HTTP or HTTPS without credentials; no redirects; certificates are verified; only the administrator sets it |
| Conversion | The CMS selects a known container and allows only the file protocol. It runs one encoder at a time, clears its environment, bounds diagnostics and checks the output size, free space and elapsed time. |
| Code | `unsafe` is forbidden in all crates of this project |

## Limitations

1. **No minimum password length.** Only empty passwords are rejected. Rate
   limits slow guessing down but do not protect a short or common password.
   Use a long one if others can reach the dashboard.
2. **HTTP is allowed**, because many local networks have no certificates.
   Then passwords, credentials and media cross the network readable. Use HTTPS
   outside a trusted network. The player accepts HTTP addresses too.
3. **One role.** All accounts have full administrative rights. Adding or
   removing another operator requires your password. There is no second
   factor. The activity view records the most recent 500 successful dashboard
   actions and sign-ins. It is a troubleshooting aid. Entries are best effort,
   can be changed by the database owner and do not cover failed requests,
   thumbnail writes, automated device traffic or CLI changes.
4. **Rate limits are per address and in memory.** A distributed attack is slowed
   only by the cost of Argon2. A restart resets the counters. Behind a proxy
   without `SIGNOX_TRUST_PROXY=true`, all users share one limit.
5. **`SIGNOX_TRUST_PROXY=true` without a proxy** lets clients forge their
   address and avoid the limits.
6. **Media are not encrypted** on the server, in backups or on the player. On
   the player they are in the private storage of the app; a rooted device or
   physical access defeats that. The same holds for its credential, which opens
   only its own content and can be revoked.
7. **The player's menu is open unless a PIN is set** in the settings. Then
   whoever has the remote control or can touch the screen can change the
   server. The PIN is stored readable on the server and on the displays and
   does not protect against Android's own settings, where the data of the app
   can be deleted. Use screen pinning or a device policy for public places.
8. **Media decoders are an attack surface** of Android. The CMS checks the
   structure of files, not every stream. Upload only files from trusted sources
   and keep devices updated.
9. **Schedules follow the clock of the display.** Whoever controls it, e.g.
   through manipulated network time, controls which schedule applies.
10. **User-installed certificate authorities are trusted** by the player, to
   support private authorities.
11. **Pairing codes** have 30 bits and live for ten minutes. Only a signed-in
    administrator can use one. Compare the device model after pairing, as
    someone in the network could also have requested a code.
12. **The webhook can reach the network of the server.** Whoever is
    administrator can make the CMS send a POST to any address that the server
    reaches, including internal ones. The content is fixed and the answer is
    not shown, apart from its status.
13. **The administrator chooses the scope of app updates.** A pilot limits
    distribution, but its installation report is self-reported by that player.
    Confirm playback on the display before promoting. Whoever is administrator and has
    the signing key controls the software of the displays. Without the key, an
    APK is refused by Android. Keep the key off the server.
14. **ffmpeg is a large attack surface.** With conversion on, it parses files
    that the structure check refused. Only the administrator can upload; run
    the container variant with its limits, or leave conversion off.
15. **No external audit** and no systematic fuzzing took place.

## Reporting

See [SECURITY.md](../SECURITY.md).
