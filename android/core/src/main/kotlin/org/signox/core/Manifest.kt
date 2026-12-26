package org.signox.core

import java.time.DateTimeException
import java.time.ZoneId
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

class Item(val mediaId: Long, val durationMs: Long?, val cover: Boolean)

class Playlist(val id: Long, val name: String, val items: List<Item>)

class Media(val id: Long, val name: String, val isVideo: Boolean, val mime: String, val size: Long, val sha256: String)

/** The build of the app that the CMS wants its displays to run. */
class AppOffer(val sha256: String, val size: Long)

/** Everything the CMS wants this display to show. Immutable. */
class Manifest(
    val revision: String,
    /** The text from the server, kept so that it can be stored unchanged. */
    val json: String,
    val deviceName: String,
    val zone: ZoneId,
    val rotation: Int,
    val volume: Int,
    /** Asked for before the menu opens, if set. */
    val menuPin: String?,
    val defaultPlaylist: Long?,
    val playlists: Map<Long, Playlist>,
    val schedules: List<Schedule>,
    val media: Map<Long, Media>,
    val app: AppOffer?,
) {
    companion object {
        private val SHA256 = Regex("[0-9a-f]{64}")

        /** Old active caches may still have usable clips despite missing
         * references. An incoming or pending replacement must be complete. */
        fun parse(revision: String, json: String, requireComplete: Boolean = false): Manifest {
            val root = JSONObject(json)
            val device = root.getJSONObject("device")
            val files = root.getJSONArray("media")
            val media = files.objects().map { m ->
                // The hash becomes a file name, so accept nothing else.
                val sha256 = m.getString("sha256")
                if (!SHA256.matches(sha256)) throw JSONException("invalid media hash")
                val size = m.getLong("size")
                if (size <= 0) throw JSONException("invalid media size")
                Media(
                    m.getLong("id"), m.getString("name"), m.getString("kind") == "video",
                    m.getString("mime"), size, sha256,
                )
            }.associateBy { it.id }
            val lists = root.getJSONArray("playlists")
            val playlists = lists.objects().map { p ->
                val items = p.getJSONArray("items").objects().map { i ->
                    val id = i.getLong("media_id")
                    if (requireComplete && id !in media) throw JSONException("missing media reference")
                    Item(id, i.longOrNull("duration_ms"), i.optString("fit") == "cover")
                }.filter { it.mediaId in media }
                Playlist(p.getLong("id"), p.getString("name"), items)
            }.associateBy { it.id }
            val defaultPlaylist = root.longOrNull("default_playlist")
            // Ignore schedules introduced by newer player protocols.
            val schedules = root.getJSONArray("schedules").objects().mapNotNull(Schedule::parse)
            if (requireComplete) {
                if (media.size != files.length() || playlists.size != lists.length()) {
                    throw JSONException("duplicate media or playlist id")
                }
                if ((defaultPlaylist != null && defaultPlaylist !in playlists) ||
                    schedules.any { it.playlistId !in playlists }
                ) throw JSONException("missing playlist reference")
            }
            return Manifest(
                revision = revision,
                json = json,
                deviceName = device.getString("name"),
                zone = try {
                    ZoneId.of(device.getString("timezone"))
                } catch (_: DateTimeException) {
                    // A zone newer than this device's timezone data.
                    ZoneId.systemDefault()
                },
                rotation = device.optInt("rotation").takeIf { it in setOf(90, 180, 270) } ?: 0,
                volume = device.optInt("volume", 100).coerceIn(0, 100),
                menuPin = device.stringOrNull("menu_pin")?.takeIf { it.isNotEmpty() },
                defaultPlaylist = defaultPlaylist,
                playlists = playlists,
                schedules = schedules,
                media = media,
                // An offer that cannot be used must not take the content down.
                app = root.optJSONObject("app")?.let { a ->
                    val sha256 = a.optString("sha256")
                    val size = a.optLong("size")
                    if (SHA256.matches(sha256) && size > 0) AppOffer(sha256, size) else null
                },
            )
        }
    }
}

internal fun JSONArray.objects(): List<JSONObject> = (0 until length()).map(::getJSONObject)

internal fun JSONObject.longOrNull(key: String): Long? = if (isNull(key)) null else getLong(key)

internal fun JSONObject.stringOrNull(key: String): String? = if (isNull(key)) null else getString(key)
