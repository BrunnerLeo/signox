package org.signox.core

import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap

class StorageFullException(neededBytes: Long, freeBytes: Long) : IOException(
    "Not enough storage: ${neededBytes / MB} MB needed, ${freeBytes / MB} MB available",
) {
    private companion object {
        const val MB = 1024 * 1024
    }
}

/** The complete file does not have the expected content. */
class CorruptDownloadException(name: String) : IOException("The download of $name is damaged")

/**
 * Media files on disk, named by their SHA-256. A file gets its final name only
 * after its content was verified, so everything under a final name is usable.
 */
class MediaStore(
    private val dir: File,
    /** Space that must stay free for the rest of the system. */
    private val reserveBytes: Long,
    private val freeBytes: () -> Long,
) {
    init {
        dir.mkdirs()
    }

    fun file(media: Media) = File(dir, media.sha256)

    private fun partial(media: Media) = File(dir, media.sha256 + PARTIAL)

    fun has(media: Media): Boolean = file(media).let { it.isFile && it.length() == media.size && media.size > 0 }

    fun missing(manifest: Manifest): List<Media> =
        manifest.media.values.filterNot(::has).distinctBy { it.sha256 }

    fun remainingBytes(media: Media): Long =
        media.size - partial(media).length().coerceAtMost(media.size)

    // On the sync thread only. A complete file left by another process or
    // changed on disk needs a hash check before activating a replacement.
    // Avoid re-reading unchanged videos for every change or network retry.
    private val checked = ConcurrentHashMap<String, Long>()
    // At most one writer owns a .part file. Never hold the publication lock
    // (this) while waiting for the network. A disconnect can cancel this
    // transfer immediately without allowing a second writer to reuse its path.
    private val writer = Any()
    @Volatile private var incoming: String? = null

    fun checkCached(media: Media): Boolean {
        if (!has(media)) return false
        val modified = file(media).lastModified()
        if (modified > 0 && checked[media.sha256] == modified) return true
        return verify(media)
    }

    fun usedBytes(): Long = dir.listFiles().orEmpty().sumOf(File::length)

    fun availableBytes(): Long = (freeBytes() - reserveBytes).coerceAtLeast(0)

    /**
     * Downloads a file, continuing an earlier attempt. [fetch] gets an offset
     * and a consumer for the real start position and the data.
     */
    fun download(media: Media, fetch: (offset: Long, consume: (Long, InputStream) -> Unit) -> Unit) = synchronized(writer) {
        synchronized(this) { incoming = media.sha256 }
        try {
            transfer(media, fetch)
        } finally {
            synchronized(this) {
                if (incoming == null) partial(media).delete()
                incoming = null
            }
        }
    }

    private fun requireCurrent(media: Media) {
        if (incoming != media.sha256) throw IOException("The download was cancelled")
    }

    private fun transfer(media: Media, fetch: (Long, (Long, InputStream) -> Unit) -> Unit) {
        val part = partial(media)
        if (part.length() > media.size) part.delete()
        val needed = media.size - part.length()
        if (needed > availableBytes()) throw StorageFullException(needed, availableBytes())

        val digest = MessageDigest.getInstance("SHA-256")
        if (part.length() < media.size) {
            try {
                fetch(part.length()) { start, input -> append(part, start, input, media, digest) }
            } catch (e: ServerException) {
                // 416: the partial file does not fit what the server has.
                if (e.status == 416) part.delete()
                throw e
            }
        } else {
            digest.update(part, part.length())
        }
        if (part.length() < media.size) throw IOException("The connection ended before ${media.name} was complete")
        if (digest.digest().hex() != media.sha256) {
            part.delete()
            throw CorruptDownloadException(media.name)
        }
        synchronized(this) {
            requireCurrent(media)
            if (!part.renameTo(file(media))) throw IOException("Cannot store ${media.name}")
            checked[media.sha256] = file(media).lastModified()
        }
    }

    private fun append(part: File, start: Long, input: InputStream, media: Media, digest: MessageDigest) {
        // Hash what is already there, then continue with the new data, so that
        // the whole file is covered with a single pass over the network data.
        if (start > 0) digest.update(part, start)
        val stream = synchronized(this) {
            requireCurrent(media)
            FileOutputStream(part, start > 0)
        }
        stream.use { out ->
            val buffer = ByteArray(BUFFER)
            var position = start
            while (true) {
                val n = input.read(buffer)
                requireCurrent(media)
                if (n < 0) break
                position += n
                if (position > media.size) {
                    out.close()
                    part.delete()
                    throw CorruptDownloadException(media.name)
                }
                out.write(buffer, 0, n)
                digest.update(buffer, 0, n)
            }
            out.fd.sync()
        }
    }

    /** Delete only after a completed digest proves corruption. A transient
     * I/O failure instead aborts this sync and leaves the current file alone. */
    @Synchronized
    fun verify(media: Media): Boolean {
        val file = file(media)
        if (!file.exists()) return false
        val digest = MessageDigest.getInstance("SHA-256")
        val modified = file.lastModified()
        checked.remove(media.sha256)
        digest.update(file, file.length())
        val intact = digest.digest().hex() == media.sha256
        if (intact) {
            checked[media.sha256] = modified
        } else if (!file.delete() && file.exists()) {
            throw IOException("Cannot remove damaged file ${media.name}")
        }
        return intact
    }

    /** Invalidate an unwanted writer under the same lock as publication. */
    @Synchronized
    fun retain(keep: Collection<Media>) {
        val names = keep.mapTo(HashSet()) { it.sha256 }
        if (incoming !in names) incoming = null
        checked.keys.retainAll(names)
        for (file in dir.listFiles().orEmpty()) {
            if (file.name.removeSuffix(PARTIAL) !in names) file.delete()
        }
    }

    private companion object {
        const val PARTIAL = ".part"
        const val BUFFER = 128 * 1024

        fun MessageDigest.update(file: File, length: Long) {
            file.inputStream().use { input ->
                val buffer = ByteArray(BUFFER)
                var left = length
                while (left > 0) {
                    val n = input.read(buffer, 0, minOf(left, buffer.size.toLong()).toInt())
                    if (n < 0) throw IOException("The file is shorter than expected")
                    update(buffer, 0, n)
                    left -= n
                }
            }
        }

        fun ByteArray.hex() = joinToString("") { "%02x".format(it) }
    }
}
