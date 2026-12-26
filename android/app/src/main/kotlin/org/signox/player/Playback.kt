package org.signox.player

import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Gravity
import android.view.SurfaceView
import android.view.TextureView
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Tracks
import androidx.media3.common.VideoSize
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.image.ImageOutput
import kotlin.math.roundToInt
import org.signox.core.Clip

/**
 * Plays a list of clips in an endless loop. ExoPlayer decodes videos in
 * hardware, prepares the next clip in advance and also handles images.
 * Belongs to the main thread.
 */
@OptIn(UnstableApi::class)
class Playback(
    private val context: Context,
    private val stage: FrameLayout,
    private val image: ImageView,
    private val onClip: (Clip) -> Unit,
    private val onFailure: (Clip, String) -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())

    @Volatile
    private var clips: List<Clip> = emptyList()
    private var video: View? = null
    private var rotation = -1
    private var videoSize = VideoSize.UNKNOWN
    private var waitingSince: Long? = null

    private val player: ExoPlayer = ExoPlayer.Builder(
        context,
        DefaultRenderersFactory(context).setEnableDecoderFallback(true),
    )
        // Files are local, so there is no need to buffer much in memory.
        .setLoadControl(
            DefaultLoadControl.Builder()
                .setBufferDurationsMs(2_500, 10_000, 250, 500)
                .setTargetBufferBytes(24 * 1024 * 1024)
                .setPrioritizeTimeOverSizeThresholds(false)
                .build(),
        )
        // The window keeps the device awake while content is on the screen.
        .setWakeMode(C.WAKE_MODE_NONE)
        .build()

    init {
        player.repeatMode = Player.REPEAT_MODE_ALL
        player.playWhenReady = true
        player.setImageOutput(object : ImageOutput {
            // Arrives on the playback thread of ExoPlayer.
            override fun onImageAvailable(presentationTimeUs: Long, bitmap: Bitmap) {
                val list = clips
                main.post { if (list === clips && list.isNotEmpty()) showImage(bitmap) }
            }

            // The next video has not drawn anything yet, so the image stays
            // until onRenderedFirstFrame to avoid a black flash.
            override fun onDisabled() = Unit
        })
        player.addListener(object : Player.Listener {
            override fun onMediaItemTransition(item: MediaItem?, reason: Int) {
                current?.let { clip ->
                    if (clip.media.isVideo && !hasSurface && waitingSince == null) waitForSurface()
                    onClip(clip)
                }
                fit()
            }

            override fun onVideoSizeChanged(size: VideoSize) {
                videoSize = size
                fit()
            }

            override fun onSurfaceSizeChanged(width: Int, height: Int) {
                if (waitingSince != null && width > 0 && height > 0) {
                    waitingSince = null
                    player.prepare()
                }
            }

            // Without a decoder for a track, ExoPlayer plays the rest and stays
            // silent about it, which would leave the screen black.
            override fun onTracksChanged(tracks: Tracks) {
                val video = C.TRACK_TYPE_VIDEO
                if (tracks.containsType(video) && !tracks.isTypeSupported(video, true)) {
                    player.stop()
                    fail("This device cannot decode the video")
                }
            }

            override fun onRenderedFirstFrame() {
                hideImage()
                current?.let(onClip)
            }

            override fun onPlayerError(error: PlaybackException) = fail(error.errorCodeName)
        })
        stage.addOnLayoutChangeListener { _, l, t, r, b, ol, ot, or, ob ->
            if (r - l != or - ol || b - t != ob - ot) stage.post(::fit)
        }
    }

    /** The clip on the screen. */
    val current: Clip? get() = clips.getOrNull(player.currentMediaItemIndex)
    val index: Int get() = player.currentMediaItemIndex
    val positionMs: Long get() = player.currentPosition
    val started: Boolean get() = player.playbackState != Player.STATE_IDLE
    private val hasSurface get() = player.surfaceSize.let { it.width > 0 && it.height > 0 }

    private fun waitForSurface() {
        waitingSince = SystemClock.elapsedRealtime()
        watched = null
        // stop() keeps the current item and position for prepare().
        if (started) player.stop()
    }

    fun play(clips: List<Clip>, index: Int, positionMs: Long) {
        this.clips = clips
        val items = clips.map { clip ->
            MediaItem.Builder()
                .setUri(Uri.fromFile(clip.file))
                .setMimeType(clip.media.mime)
                .apply { clip.durationMs?.let(::setImageDurationMs) }
                .build()
        }
        // A cached program can start before Android has attached the view.
        // Preparing then moves a running decoder from a placeholder to the
        // real surface. Some decoders keep returning black buffers afterwards.
        watched = null
        waitingSince = null
        if (clips[index].media.isVideo && !hasSurface) waitForSurface()
        player.setMediaItems(items, index, positionMs)
        if (waitingSince == null) player.prepare()
        player.play()
    }

    fun stop() {
        waitingSince = null
        clips = emptyList()
        player.stop()
        player.clearMediaItems()
        hideImage()
        // Removes the last picture from the surface.
        val old = rotation
        rotation = -1
        if (old >= 0) setRotation(old)
    }

    fun release() {
        waitingSince = null
        clips = emptyList()
        player.release()
        hideImage()
        video?.let(stage::removeView)
    }

    fun setVolume(percent: Int) {
        player.volume = percent / 100f
    }

    /** Turns the picture clockwise by 0, 90, 180 or 270 degrees. */
    fun setRotation(degrees: Int) {
        if (degrees == rotation) return
        val parent = stage.parent as View
        if (degrees != 0 && rotation > 0) {
            // A TextureView can stay attached across two rotated layouts.
            rotation = degrees
            layoutStage(parent.width, parent.height)
            return
        }
        if (current?.media?.isVideo == true && started) waitForSurface()
        rotation = degrees
        video?.let(stage::removeView)
        // SurfaceView lets the display hardware show frames directly, which
        // costs the least, but it cannot be rotated.
        video = if (degrees == 0) {
            SurfaceView(context).also(player::setVideoSurfaceView)
        } else {
            TextureView(context).also(player::setVideoTextureView)
        }
        stage.addView(video, 0, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.CENTER))
        layoutStage(parent.width, parent.height)
    }

    /** Swaps the sides of the stage if the picture is turned by a quarter. */
    fun layoutStage(width: Int, height: Int) {
        val quarter = rotation == 90 || rotation == 270
        val full = FrameLayout.LayoutParams.MATCH_PARENT
        val params = stage.layoutParams as FrameLayout.LayoutParams
        params.width = if (quarter && width > 0) height else full
        params.height = if (quarter && height > 0) width else full
        params.gravity = Gravity.CENTER
        stage.layoutParams = params
        stage.rotation = rotation.coerceAtLeast(0).toFloat()
        fit()
    }

    private fun fit() {
        val cover = current?.cover ?: false
        image.scaleType = if (cover) ImageView.ScaleType.CENTER_CROP else ImageView.ScaleType.FIT_CENTER
        val view = video ?: return
        val (width, height) = videoSize.run { width * pixelWidthHeightRatio to height.toFloat() }
        if (width <= 0 || height <= 0 || stage.width == 0 || stage.height == 0) return
        val (x, y) = stage.width / width to stage.height / height
        val scale = if (cover) maxOf(x, y) else minOf(x, y)
        val params = view.layoutParams
        val (w, h) = (width * scale).roundToInt() to (height * scale).roundToInt()
        if (params.width != w || params.height != h) {
            params.width = w
            params.height = h
            view.layoutParams = params
        }
    }

    private fun showImage(bitmap: Bitmap) {
        fit()
        image.setImageBitmap(bitmap)
        image.visibility = View.VISIBLE
    }

    private fun hideImage() {
        image.visibility = View.GONE
        image.setImageDrawable(null)
    }

    private fun fail(reason: String) {
        current?.let { onFailure(it, reason) }
    }

    // ---- Watchdog -----------------------------------------------------------

    private var watched: Pair<Int, Long>? = null
    private var stuckSince = 0L

    /** Call regularly. Some decoders stop without reporting an error. */
    fun watch(nowMs: Long) {
        waitingSince?.let { start ->
            if (nowMs - start >= STUCK_MS) {
                waitingSince = null
                fail("The display did not provide a video surface")
            }
            return
        }
        if (clips.isEmpty() || player.playbackState == Player.STATE_IDLE) {
            watched = null
            return
        }
        val now = player.currentMediaItemIndex to player.currentPosition
        if (now != watched) {
            watched = now
            stuckSince = nowMs
        } else if (nowMs - stuckSince > STUCK_MS) {
            watched = null
            fail("Playback stopped without an error")
        }
    }

    private companion object {
        const val STUCK_MS = 15_000
    }
}
