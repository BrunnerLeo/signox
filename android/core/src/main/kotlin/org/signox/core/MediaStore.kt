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
        manifest.media.values.filter { !has(it) || unreadable(it) }.distinctBy { it.sha256 }

    fun remainingBytes(media: Media): Long =
        media.size - partial(media).length().coerceAtMost(media.size)

    // Publication replaces this object, even on filesystems where two
    // versions of a file can have exactly the same timestamp and length.
    private class Check(@Volatile var verifiedAt: Long = 0)
    private val checked = ConcurrentHashMap<String, Check>()
    // Consecutive read errors per file. The old copy stays in place until a
    // replacement has arrived in full and been verified.
    private val readErrors = ConcurrentHashMap<String, Int>()
    private fun unreadable(media: Media) = (readErrors[media.sha256] ?: 0) >= MAX_READ_ERRORS
    // At most one writer owns a .part file. Never hold the publication lock
    // (this) while waiting for the network. A disconnect can cancel this
    // transfer immediately without allowing a second writer to reuse its path.
    private val writer = Any()
    @Volatile private var incoming: String? = null

    /** False if the file has to be fetched. A read error can be temporary, so
     * the first ones are thrown and only a lasting one asks for a new copy. */
    fun checkCached(media: Media): Boolean {
        if (!has(media) || unreadable(media)) return false
        val modified = file(media).lastModified()
        if (modified > 0 && checked[media.sha256]?.verifiedAt == modified) return true
        return try {
            verify(media).also { readErrors.remove(media.sha256) }
        } catch (e: IOException) {
            readErrors[media.sha256] = (readErrors[media.sha256] ?: 0) + 1
            if (!unreadable(media)) throw e
            false
        }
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
        // Without room for both, a copy that cannot be read has no value.
        if (needed > availableBytes() && unreadable(media)) file(media).delete()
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
            checked[media.sha256] = Check(file(media).lastModified())
            readErrors.remove(media.sha256)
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
    fun verify(media: Media, open: (File) -> InputStream = File::inputStream): Boolean {
        val file = file(media)
        while (true) {
            val modified: Long
            val size: Long
            val check = synchronized(this) {
                if (!file.exists()) return false
                modified = file.lastModified()
                size = file.length()
                checked.getOrPut(media.sha256) { Check() }.also { it.verifiedAt = 0 }
            }
            // A large disk read must not stop another clip from recovering.
            val digest = MessageDigest.getInstance("SHA-256")
            digest.update(file, size, open)
            val intact = digest.digest().hex() == media.sha256
            synchronized(this) {
                if (checked[media.sha256] === check) {
                    if (modified != file.lastModified() || size != file.length()) {
                        throw IOException("The cached file changed during verification")
                    }
                    if (intact) {
                        check.verifiedAt = modified
                    } else {
                        checked.remove(media.sha256)
                        if (!file.delete() && file.exists()) throw IOException("Cannot remove damaged file ${media.name}")
                    }
                    return intact
                }
                // Cleanup or publication replaced the file. Discard this
                // result and check what is now at the path.
            }
        }
    }

    /** Invalidate an unwanted writer under the same lock as publication. */
    @Synchronized
    fun retain(keep: Collection<Media>) {
        val names = keep.mapTo(HashSet()) { it.sha256 }
        if (incoming !in names) incoming = null
        checked.keys.retainAll(names)
        readErrors.keys.retainAll(names)
        for (file in dir.listFiles().orEmpty()) {
            if (file.name.removeSuffix(PARTIAL) !in names) file.delete()
        }
    }

    private companion object {
        const val PARTIAL = ".part"
        const val MAX_READ_ERRORS = 3
        const val BUFFER = 128 * 1024

        fun MessageDigest.update(file: File, length: Long, open: (File) -> InputStream = File::inputStream) {
            open(file).use { input ->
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
