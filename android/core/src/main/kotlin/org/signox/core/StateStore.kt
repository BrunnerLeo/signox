package org.signox.core

import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/** The connection to a CMS. [token] is null until the display is paired. */
data class Connection(
    val server: String,
    val pin: String? = null,
    val token: String? = null,
    val pairing: PairingOffer? = null,
)

/** Where playback was, to continue there after a restart. */
data class Position(val playlistId: Long, val index: Int, val mediaId: Long, val positionMs: Long)

/** Small files that are replaced atomically, so a crash leaves old or new. */
class StateStore(private val dir: File) {
    init {
        dir.mkdirs()
    }

    @Synchronized
    private fun write(name: String, json: JSONObject?) {
        val target = File(dir, name)
        if (json == null) {
            target.delete()
            return
        }
        val temp = File(dir, "$name.new")
        FileOutputStream(temp).use {
            it.write(json.toString().encodeToByteArray())
            it.fd.sync()
        }
        if (!temp.renameTo(target)) throw IOException("Cannot replace $target")
    }

    /** Unreadable state counts as absent. */
    private fun <T> read(name: String, parse: (JSONObject) -> T): T? = try {
        File(dir, name).takeIf(File::exists)?.readText()?.let { parse(JSONObject(it)) }
    } catch (_: IOException) {
        null
    } catch (_: JSONException) {
        null
    }

    // One writer per process. Publish only after the atomic disk update so
    // the UI and reporting thread never block on a read or see unsaved data.
    @Volatile
    var connection: Connection? = read("connection.json") {
            val server = CmsClient.normalize(it.getString("server")) ?: throw JSONException("invalid server")
            val pairing = it.optJSONObject("pairing")?.let { offer ->
                PairingOffer(offer.getString("code"), offer.getString("secret"), offer.getLong("expires_in_ms"))
            }
            Connection(server, it.stringOrNull("pin"), it.stringOrNull("token"), pairing)
        }
        @Synchronized set(value) {
            if (value == null) {
                // A failed previous write can also contain a credential.
                // Keep the committed one until the last removal succeeds.
                Files.deleteIfExists(File(dir, "connection.json.new").toPath())
                Files.deleteIfExists(File(dir, "connection.json").toPath())
            } else write("connection.json", value.let {
                JSONObject().put("server", it.server).put("pin", it.pin).put("token", it.token)
                    .put("pairing", it.pairing?.let { offer ->
                        JSONObject().put("code", offer.code).put("secret", offer.secret).put("expires_in_ms", offer.expiresInMs)
                    })
            })
            field = value
        }

    /** A damaged or unreadable file is not evidence that the user signed out. */
    internal val connectionRemoved get() = Files.notExists(File(dir, "connection.json").toPath())

    private fun manifest(name: String, requireComplete: Boolean) = read(name) {
        Manifest.parse(it.getString("revision"), it.getString("content"), requireComplete)
    }

    private fun write(name: String, manifest: Manifest?) = write(name, manifest?.let {
        JSONObject().put("revision", it.revision).put("content", it.json)
    })

    /** Content that is completely stored and in use. */
    var active: Manifest?
        get() = manifest("active.json", requireComplete = false)
        set(value) = write("active.json", value)

    /** Newer content whose files are still being downloaded. */
    var pending: Manifest?
        get() = manifest("pending.json", requireComplete = true)
        set(value) = write("pending.json", value)

    var position: Position?
        get() = read("position.json") {
            Position(it.getLong("playlist"), it.getInt("index"), it.getLong("media"), it.getLong("position"))
        }
        set(value) = write("position.json", value?.let {
            JSONObject().put("playlist", it.playlistId).put("index", it.index)
                .put("media", it.mediaId).put("position", it.positionMs)
        })

    /** SHA-256 of the build of the app that was handed to the system or refused. */
    var triedApp: String?
        get() = read("app.json") { it.getString("tried") }
        set(value) = write("app.json", value?.let { JSONObject().put("tried", it) })

    /** Messages for the CMS that were not sent yet. */
    var events: List<JSONObject>
        get() = read("events.json") { json -> json.getJSONArray("events").let { a -> List(a.length(), a::getJSONObject) } }.orEmpty()
        set(value) = write("events.json", if (value.isEmpty()) null else JSONObject().put("events", JSONArray(value)))
}
