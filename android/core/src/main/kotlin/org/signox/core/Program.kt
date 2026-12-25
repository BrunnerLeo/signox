package org.signox.core

import java.io.File

/** One entry of a playlist that can be played right now. */
data class Clip(
    val media: Media,
    val file: File,
    /** Set for images; videos play in full. */
    val durationMs: Long?,
    val cover: Boolean,
)

/** What to play. [clips] is empty if there is nothing playable. */
class Selection(
    val playlistId: Long?,
    val scheduleId: Long?,
    val clips: List<Clip>,
    /** Content is assigned for now, even if it is not playable. */
    val expected: Boolean,
    val untilMs: Long?,
) {
    /** Equal keys mean that running playback can simply continue. */
    val key: List<Any?> = clips.map { listOf(it.media.sha256, it.durationMs, it.cover) }
}

/**
 * Chooses the playlist for [nowMs]. Files that are missing or in [unplayable]
 * (by hash) are left out; a playlist without any usable file is skipped in
 * favour of the next schedule or the default playlist.
 */
fun Manifest.select(nowMs: Long, store: MediaStore, unplayable: Set<String> = emptySet()): Selection {
    val clips = HashMap<Long, List<Clip>>()
    fun clipsOf(id: Long) = clips.getOrPut(id) {
        playlists[id]?.items.orEmpty().mapNotNull { item ->
            media[item.mediaId]
                ?.takeIf { it.sha256 !in unplayable && store.has(it) }
                ?.let { Clip(it, store.file(it), if (it.isVideo) null else item.durationMs ?: 10_000, item.cover) }
        }
    }
    val result = resolve(schedules, defaultPlaylist, zone, nowMs) { clipsOf(it).isNotEmpty() }
    val expected = result.playlistId != null ||
        resolve(schedules, defaultPlaylist, zone, nowMs) { !playlists[it]?.items.isNullOrEmpty() }.playlistId != null
    return Selection(result.playlistId, result.scheduleId, result.playlistId?.let(::clipsOf).orEmpty(), expected, result.untilMs)
}
