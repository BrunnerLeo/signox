package org.signox.core

import java.io.File
import java.io.IOException
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.thread
import kotlin.concurrent.withLock
import kotlin.random.Random
import org.json.JSONArray
import org.json.JSONObject

/** What the player currently needs or does, for the user interface. */
sealed interface Phase {
    /** No server is configured. */
    data object NeedsServer : Phase

    /** A saved [code] stays visible until the CMS confirms it expired. */
    data class Pairing(val code: String?, val error: String?) : Phase

    /** Paired. Whether something plays depends on [Agent.active]. */
    data object Ready : Phase
}

data class SyncState(val pendingBytes: Long = 0, val error: String? = null)

/** What the screen shows at the moment; part of every status report. */
data class PlaybackState(
    /** `playing`, `idle` or `error`, as defined by the device API. */
    val playback: String = "idle",
    val playlistId: Long? = null,
    val scheduleId: Long? = null,
    val mediaId: Long? = null,
)

/**
 * Lets the agent replace the running app with the build that the CMS offers.
 * [installed] is the SHA-256 of the running build, or null if it is unknown.
 * [install] gets the verified file and throws [IOException] with the reason
 * if it cannot be used.
 */
class AppUpdates(val store: MediaStore, val installed: () -> String?, val install: (File) -> Unit)

data class DeviceInfo(val model: String, val appVersion: String, val osVersion: String)

/**
 * Pairs with the CMS, keeps the content up to date and reports the status, on
 * its own threads. Playback never waits for any of this: it uses [active],
 * which changes only once all files of the new content are stored.
 */
class Agent(
    private val state: StateStore,
    private val media: MediaStore,
    private val device: DeviceInfo,
    private val listener: Listener,
    private val timing: Timing = Timing(),
    private val updates: AppUpdates? = null,
) {
    /** Called on the threads of the agent. */
    interface Listener {
        fun onPhase(phase: Phase)

        /** New content is active, or missing files are available again. */
        fun onContent()

        fun onSync(state: SyncState) {}
    }

    class Timing(
        val longPollSeconds: Int = 50,
        val pairingPollMs: Long = 3_000,
        val reportMs: Long = 60_000,
        val firstRetryMs: Long = 2_000,
        val lastRetryMs: Long = 60_000,
    )

    @Volatile
    var active: Manifest? = state.active
        private set

    @Volatile
    private var pending: Manifest? = state.pending?.takeIf { it.revision != active?.revision }

    /**
     * The PIN for the menu, from the newest content that the CMS has sent. It
     * does not wait for the files of that content: a PIN is set when someone
     * should be kept out now.
     */
    val menuPin: String? get() = (pending ?: active)?.menuPin

    @Volatile
    var phase: Phase = Phase.NeedsServer
        private set

    @Volatile
    var sync = SyncState()
        private set

    /** Files that playback may still have open; they are not deleted. */
    @Volatile
    var inUse: Collection<Media> = emptyList()

    private val lock = ReentrantLock()
    private val wake = lock.newCondition()
    private var wakeUps = 0

    @Volatile
    private var running: Session? = null

    // Activity stops cancel network work, but they must not cancel a
    // confirmed revocation that could not yet be written to storage.
    @Volatile
    private var unpairedToSave: Connection? = null

    private var playback = PlaybackState()
    /** Identifies queued work from this pairing, even across activity restarts. */
    @Volatile
    var pairingGeneration = 0L
        private set
    private val events = ArrayDeque(state.events)
    private var reportDue = false

    /** One start/stop cycle, so that late threads of an old one do nothing. */
    private class Session(@Volatile var stopped: Boolean = false)

    private class StoppedException : RuntimeException()

    init {
        // A 0.2.0 player may already have queued an exception message for
        // delivery. Strip it in memory even if storage is temporarily full.
        var redacted = false
        for (event in events) {
            if (event.optString("code") == "crash" &&
                event.optString("message").startsWith("The app restarted after an error: ")
            ) {
                event.put("message", "The app restarted after an error.")
                redacted = true
            }
        }
        if (redacted) saveEvents()

        // A newly saved server has neither a token nor a pending offer.
        // Finish a change interrupted before cleanup, before the screen,
        // pairing loop or event reporter can use the previous server's data.
        val saved = state.connection
        if (saved == null && !state.connectionRemoved) {
            // Until the credential is readable again, neither expose the
            // old program nor destroy files we may still need for recovery.
            active = null
            pending = null
            events.clear()
        } else if (saved?.token == null && saved?.pairing == null) {
            forget()
        }
    }

    // ---- Control, callable from any thread --------------------------------

    @Synchronized
    fun start() {
        if (running != null) return
        val session = Session()
        running = session
        thread(name = "signox-sync", isDaemon = true) { quietly { syncLoop(session) } }
        thread(name = "signox-report", isDaemon = true) { quietly { reportLoop(session) } }
    }

    @Synchronized
    fun stop() {
        running?.stopped = true
        running = null
        wake()
    }

    /** Ends waiting times, e.g. because the network is back. */
    fun wake() = lock.withLock {
        wakeUps++
        wake.signalAll()
    }

    /** Uses another server from now on. Content of the old one is dropped. */
    fun connect(server: String, pin: String?) = change(Connection(server, pin))

    /** Forgets the server and all content. */
    fun disconnect() = change(null)

    @Synchronized
    private fun change(connection: Connection?) {
        val restart = running != null
        stop()
        try {
            synchronized(content) {
                // Commit the new server before discarding anything. If the
                // disk write fails, the previous offline program stays usable.
                state.connection = connection
                forget()
                unpairedToSave = null
                phase = if (connection == null) Phase.NeedsServer else Phase.Pairing(null, null)
            }
            listener.onContent()
        } finally {
            // A full disk can reject the connection write. Leave the agent
            // ready to accept the next attempt without an activity restart.
            if (restart) start()
        }
    }

    fun playbackChanged(state: PlaybackState, pairing: Long = pairingGeneration) = lock.withLock {
        if (pairing != pairingGeneration) return@withLock
        if (state != playback) {
            playback = state
            reportDue = true
            wake.signalAll()
        }
    }

    /** Queues a message for the administrator. */
    fun event(code: String, message: String, at: Long = System.currentTimeMillis(), pairing: Long = pairingGeneration) = lock.withLock {
        if (pairing != pairingGeneration) return@withLock
        if (events.size >= MAX_EVENTS) events.removeFirst()
        events.addLast(JSONObject().put("at", at).put("code", code).put("message", message))
        saveEvents()
        reportDue = true
        wake.signalAll()
    }

    fun savePosition(position: Position, pairing: Long) = synchronized(content) {
        if (pairing == pairingGeneration && active != null) state.position = position
    }

    /** Messages often matter most when there is no connection and power fails. */
    private fun saveEvents() = try {
        state.events = events.toList()
    } catch (_: IOException) {
        // They are still sent unless the app ends before.
    }

    /**
     * Playback failed on this file. A damaged copy is deleted and fetched
     * again; returns false in that case and true if the copy is intact.
     */
    fun checkFile(file: Media): Boolean {
        val intact = try {
            media.verify(file)
        } catch (_: IOException) {
            // Count this as a playback failure and apply the normal retry
            // limit. Trying again forever could conceal other usable clips.
            media.has(file)
        }
        if (!intact) wake()
        return intact
    }

    // ---- Synchronisation --------------------------------------------------

    /** Guards changes of [active] and [pending] against [connect]. */
    private val content = Any()

    private inline fun quietly(block: () -> Unit) = try {
        block()
    } catch (_: StoppedException) {
    }

    private fun Session.check() {
        if (stopped) throw StoppedException()
    }

    /** Waits up to [ms] or until [until] holds; returns early on [wake]. */
    private fun Session.pause(ms: Long, until: () -> Boolean = { false }) = lock.withLock {
        val deadline = System.nanoTime() + ms * 1_000_000
        val before = wakeUps
        while (!stopped && wakeUps == before && !until()) {
            val left = deadline - System.nanoTime()
            if (left <= 0) break
            wake.awaitNanos(left)
        }
        check()
    }

    private fun Session.set(phase: Phase) = synchronized(content) {
        check()
        if (phase != this@Agent.phase) {
            this@Agent.phase = phase
            listener.onPhase(phase)
        }
    }

    private fun Session.set(sync: SyncState) = synchronized(content) {
        check()
        if (sync == this@Agent.sync) return@synchronized
        val errorChanged = sync.error != this@Agent.sync.error
        this@Agent.sync = sync
        listener.onSync(sync)
        if (errorChanged) lock.withLock {
            reportDue = true
            wake.signalAll()
        }
    }

    private fun syncLoop(session: Session) {
        clearInstalledUpdate(session)
        var failures = 0
        while (true) {
            session.check()
            val unpaired = unpairedToSave
            if (unpaired != null) {
                persistRevocation(session, unpaired)
                continue
            }
            val connection = state.connection
            if (connection == null) {
                session.set(Phase.NeedsServer)
                session.pause(Long.MAX_VALUE / 2_000_000)
                continue
            }
            try {
                val client = CmsClient(connection.server, connection.pin)
                val token = connection.token
                if (token == null) {
                    pair(session, client, connection)
                } else {
                    session.set(Phase.Ready)
                    synchronise(session, client, token)
                }
                failures = 0
            } catch (e: IOException) {
                session.check()
                if (e is ServerException && e.code == "device_revoked") {
                    revoked(session, connection)
                    continue
                }
                val message = e.message ?: e.javaClass.simpleName
                if (connection.token == null) {
                    session.set(Phase.Pairing(state.connection?.pairing?.code, message))
                } else {
                    session.set(sync.copy(error = message))
                }
                // Jitter keeps many displays from returning all at once.
                val delay = (timing.firstRetryMs shl failures.coerceAtMost(10)).coerceAtMost(timing.lastRetryMs)
                failures++
                session.pause((delay * Random.nextDouble(0.75, 1.25)).toLong())
            }
        }
    }

    /** Android starts a new process after installation. Release the verified
     * APK before the first network request, even if the CMS is still offline.
     * Keep interrupted downloads and previously refused offers intact. */
    private fun clearInstalledUpdate(session: Session) {
        val updates = updates ?: return
        val offered = (pending ?: active)?.app?.sha256 ?: return
        if (state.triedApp != offered || updates.installed() != offered) return
        synchronized(content) {
            session.check()
            updates.store.retain(emptyList())
            state.triedApp = null
        }
    }

    private fun pair(session: Session, client: CmsClient, connection: Connection) {
        // Save before showing a code. If the approval response is lost, the
        // server can still confirm this exact credential after an app restart.
        val offer = connection.pairing ?: client.startPairing(device.model).also {
            synchronized(content) {
                session.check()
                state.connection = connection.copy(pairing = it)
            }
        }
        // Only the CMS knows whether a code expired while we were offline.
        if (connection.pairing == null) {
            session.set(Phase.Pairing(offer.code, null))
            session.pause(timing.pairingPollMs)
        }
        while (true) {
            session.check()
            val status = client.pollPairing(offer.secret)
            if (status == PairingState.PENDING) {
                session.set(Phase.Pairing(offer.code, null))
                session.pause(timing.pairingPollMs)
                continue
            }
            synchronized(content) {
                session.check()
                val token = offer.secret.takeIf { status == PairingState.PAIRED }
                state.connection = connection.copy(token = token, pairing = null)
            }
            if (status == PairingState.EXPIRED) session.set(Phase.Pairing(null, null))
            return
        }
    }

    /** The administrator withdrew access, so the content has to go as well. */
    private fun revoked(session: Session, connection: Connection) {
        synchronized(content) {
            session.check()
            unpairedToSave = connection.copy(token = null, pairing = null)
            forget()
            session.set(Phase.Pairing(null, null))
        }
        listener.onContent()
    }

    private fun persistRevocation(session: Session, unpaired: Connection) {
        // Never retry the revoked credential to find out what we already
        // know. The disk may recover while the CMS is still unreachable.
        try {
            synchronized(content) {
                session.check()
                state.connection = unpaired
                unpairedToSave = null
            }
            session.set(Phase.Pairing(null, null))
        } catch (_: IOException) {
            session.set(Phase.Pairing(null, "Cannot save the pairing change. Check the device storage."))
            session.pause(timing.firstRetryMs)
        }
    }

    private fun forget() {
        sync = SyncState()
        state.triedApp = null
        active = null
        pending = null
        state.active = null
        state.pending = null
        state.position = null
        // Open file descriptors stay valid until playback stops. Do not
        // leave those files available to a later pairing.
        media.retain(emptyList())
        updates?.store?.retain(emptyList())
        lock.withLock {
            pairingGeneration++
            playback = PlaybackState()
            events.clear()
            saveEvents()
        }
    }

    /** One round: ask for changes, download what is missing, switch over. */
    private fun synchronise(session: Session, client: CmsClient, token: String) {
        val current = pending ?: active
        // Waiting long for news is right only when nothing is left to fetch.
        val complete = pending == null && current != null && media.missing(current).isEmpty() && appToFetch() == null
        val fresh = client.manifest(token, current?.revision, if (complete) timing.longPollSeconds else 0)
        if (fresh != null) synchronized(content) {
            session.check()
            // An administrator may also have undone a change that was pending.
            pending = fresh.takeIf { it.revision != active?.revision }
            state.pending = pending
        }
        session.check()
        val target = pending ?: active ?: return
        clean(session)
        if (target === pending) {
            for (file in target.media.values) {
                session.check()
                media.checkCached(file)
            }
        }
        fetch(session, client, token, target)
        if (target === pending && media.missing(target).isEmpty()) {
            synchronized(content) {
                session.check()
                state.active = target
                active = target
                state.pending = null
                pending = null
            }
            listener.onContent()
            // The next round can wait long for news; do not keep old files until then.
            clean(session)
        }
        if (media.missing(target).isEmpty()) session.set(SyncState())
        // Last, because the content matters more than a newer app.
        update(session, client, token)
    }

    /**
     * Fetches the build of the app that the CMS offers and has it installed.
     * Each build is handed to the system once. The mark is stored, so that a
     * build that Android refuses, or that nobody confirms on the screen, does
     * not come up again after every restart. Offering no build or another one
     * removes the mark.
     */
    private fun update(session: Session, client: CmsClient, token: String) {
        val updates = updates ?: return
        val offer = (pending ?: active)?.app
        if (offer == null || offer.sha256 == updates.installed()) {
            if (state.triedApp != null) state.triedApp = null
            return updates.store.retain(emptyList())
        }
        if (appToFetch()?.sha256 != offer.sha256) return
        val file = Media(0, "the app update", false, "application/vnd.android.package-archive", offer.size, offer.sha256)
        updates.store.retain(listOf(file))
        val refused = { reason: String? ->
            state.triedApp = offer.sha256
            event("app_update", "The app update was not installed: $reason")
        }
        try {
            if (!updates.store.checkCached(file)) updates.store.download(file) { offset, consume ->
                session.check()
                client.downloadApp(token, offset) { start, input -> consume(start, input.guarded(session)) }
            }
            session.check()
            state.triedApp = offer.sha256
            updates.install(updates.store.file(file))
        } catch (e: StoppedException) {
            throw e
        } catch (e: IOException) {
            // The loop deals with a display that was revoked.
            if (e is ServerException && e.status == 401) throw e
            val handedOver = state.triedApp == offer.sha256
            val sameNextTime = e is StorageFullException || e is CorruptDownloadException ||
                (e is ServerException && e.status in 400..499)
            if (handedOver || sameNextTime) return refused(e.message)
            // No connection or a server in trouble: the next round continues
            // the download. The content of this round is in place already.
            throw e
        } catch (e: RuntimeException) {
            // The system forbids installations, for example by a device policy.
            refused(e.message ?: e.javaClass.simpleName)
        }
    }

    /** The offered build, if it is not the running one and was not tried yet. */
    private fun appToFetch(): AppOffer? {
        val updates = updates ?: return null
        val offer = (pending ?: active)?.app ?: return null
        val installed = updates.installed() ?: return null
        return offer.takeIf { it.sha256 != installed && it.sha256 != state.triedApp }
    }

    private fun clean(session: Session) = synchronized(content) {
        session.check()
        media.retain(active?.media?.values.orEmpty() + pending?.media?.values.orEmpty() + inUse)
    }

    private fun fetch(session: Session, client: CmsClient, token: String, target: Manifest) {
        val missing = media.missing(target)
        var remaining = missing.sumOf(media::remainingBytes)
        val started = System.nanoTime()
        var failure: IOException? = null
        for (file in missing) {
            session.set(SyncState(remaining, sync.error))
            val needed = media.remainingBytes(file)
            try {
                media.download(file) { offset, consume ->
                    session.check()
                    client.download(token, file.id, offset) { start, input -> consume(start, input.guarded(session)) }
                }
                remaining -= needed
                session.check()
                if (target === active) listener.onContent()
            } catch (e: IOException) {
                // Problems with one file should not hold up the others.
                val onlyThisFile = e is StorageFullException || e is CorruptDownloadException ||
                    (e is ServerException && e.status == 404)
                if (!onlyThisFile) throw e
                failure = failure ?: IOException("${file.name}: ${e.message}", e)
            }
            // Look for newer content before spending more time on this one.
            if (System.nanoTime() - started > 30_000_000_000) break
        }
        failure?.let { throw it }
    }

    /** Lets [stop] interrupt a long download. */
    private fun java.io.InputStream.guarded(session: Session) = object : java.io.FilterInputStream(this) {
        override fun read(b: ByteArray, off: Int, len: Int): Int {
            session.check()
            return super.read(b, off, len)
        }
    }

    // ---- Status reports ---------------------------------------------------

    private fun reportLoop(session: Session) {
        while (true) {
            session.check()
            val connection = state.connection
            if (connection?.token != null && phase == Phase.Ready && unpairedToSave == null) {
                val (report, sent) = lock.withLock {
                    session.check()
                    reportDue = false
                    statusReport() to events.toList()
                }
                try {
                    CmsClient(connection.server, connection.pin).report(connection.token, report)
                    if (sent.isNotEmpty()) lock.withLock {
                        events.removeAll { e -> sent.any { it === e } }
                        saveEvents()
                    }
                } catch (_: IOException) {
                    // The synchronisation reports connection problems. Events
                    // stay queued for the next report.
                }
            }
            // Bundles changes that follow each other quickly.
            session.pause(minOf(1_000, timing.reportMs))
            session.pause(timing.reportMs) { reportDue }
        }
    }

    private fun statusReport(): JSONObject = JSONObject()
        .put("app_version", device.appVersion)
        .put("os_version", device.osVersion)
        .put("revision", active?.revision ?: JSONObject.NULL)
        .put("playback", playback.playback)
        .put("playlist_id", playback.playlistId ?: JSONObject.NULL)
        .put("schedule_id", playback.scheduleId ?: JSONObject.NULL)
        .put("media_id", playback.mediaId ?: JSONObject.NULL)
        .put("cache_bytes", media.usedBytes())
        .put("free_bytes", media.availableBytes())
        .put("pending_bytes", sync.pendingBytes)
        .put("sync_error", sync.error ?: JSONObject.NULL)
        .put("clock_ms", System.currentTimeMillis())
        .put("app_sha256", updates?.installed() ?: JSONObject.NULL)
        .put("events", JSONArray(events))

    private companion object {
        const val MAX_EVENTS = 50
    }
}
