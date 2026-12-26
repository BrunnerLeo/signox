package org.signox.player

import android.graphics.PixelFormat
import android.graphics.SurfaceTexture
import android.os.SystemClock
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.TextureView
import android.widget.FrameLayout
import android.widget.ImageView
import androidx.media3.common.Player
import java.io.File
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers
import org.signox.core.Clip
import org.signox.core.Media

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class PlaybackTest {
    private val context get() = RuntimeEnvironment.getApplication()
    private lateinit var playback: Playback
    private lateinit var stage: FrameLayout
    private lateinit var texture: SurfaceTexture
    private lateinit var output: Surface
    private val failures = mutableListOf<Clip>()
    private val player get() = ReflectionHelpers.getField<Player>(playback, "player")
    private val video = clip("red-2s.mp4", true)

    private fun clip(name: String, video: Boolean): Clip {
        val file = File(System.getenv("SIGNOX_TESTDATA"), "media/$name")
        val media = Media(1, name, video, if (video) "video/mp4" else "image/png", file.length(), "0".repeat(64))
        return Clip(media, file, if (video) null else 5000L, false)
    }

    @Before
    fun create() {
        stage = FrameLayout(context)
        FrameLayout(context).addView(stage)
        texture = SurfaceTexture(false)
        output = Surface(texture)
        playback = Playback(context, stage, ImageView(context), {}, { clip, _ -> failures += clip })
        playback.setRotation(0)
    }

    @After
    fun close() {
        playback.release()
        output.release()
        texture.release()
    }

    private val holder get() = shadowOf(stage.getChildAt(0) as SurfaceView).fakeSurfaceHolder

    private fun surface(width: Int, height: Int) {
        // The default Robolectric holder has no Surface. Supply one before
        // the size callback, in the same order as SurfaceView on Android.
        val real = object : SurfaceHolder by holder {
            override fun getSurface() = output
        }
        holder.callbacks.forEach { it.surfaceCreated(real) }
        holder.emitSurfaceChanged(PixelFormat.RGBA_8888, width, height)
    }

    @Test
    fun `a cold start prepares video only after the actual surface has a size`() {
        playback.play(listOf(video), 0, 750)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        surface(1280, 0)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        assertSame(output, ReflectionHelpers.getField<Surface>(player, "videoOutput"))
        surface(1280, 720)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        assertEquals(750L, player.currentPosition)
    }

    @Test
    fun `a rotated display waits for its texture and keeps the selected item`() {
        playback.setRotation(90)
        playback.play(listOf(clip("poster.png", false), video), 1, 200)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        val view = stage.getChildAt(0) as TextureView
        val texture = SurfaceTexture(false)
        val listener = requireNotNull(view.surfaceTextureListener)
        try {
            listener.onSurfaceTextureAvailable(texture, 720, 1280)
            assertNotEquals(Player.STATE_IDLE, player.playbackState)
            assertEquals(1, player.currentMediaItemIndex)
            assertEquals(200L, player.currentPosition)
        } finally {
            listener.onSurfaceTextureDestroyed(texture)
            texture.release()
        }
    }

    @Test
    fun `a late surface cannot start a cancelled program`() {
        playback.play(listOf(video), 0, 0)
        val old = holder
        playback.stop()
        assertTrue(old.callbacks.isEmpty())
        old.emitSurfaceChanged(PixelFormat.RGBA_8888, 1280, 720)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        surface(1280, 720)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        playback.play(listOf(video), 0, 0)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
    }

    @Test
    fun `turning a running video waits for each new surface at the same position`() {
        surface(1280, 720)
        playback.play(listOf(clip("poster.png", false), video), 1, 275)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        playback.setRotation(90)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        val view = stage.getChildAt(0) as TextureView
        requireNotNull(view.surfaceTextureListener).onSurfaceTextureAvailable(texture, 720, 1280)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        assertEquals(1, player.currentMediaItemIndex)
        assertEquals(275L, player.currentPosition)
        playback.setRotation(270)
        assertSame(view, stage.getChildAt(0))
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        playback.setRotation(0)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        surface(1280, 720)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        assertEquals(1, player.currentMediaItemIndex)
        assertEquals(275L, player.currentPosition)
    }

    @Test
    fun `an absent surface fails once and cannot start video after timeout`() {
        playback.play(listOf(video), 0, 0)
        val start = SystemClock.elapsedRealtime()
        playback.watch(start)
        playback.watch(start + 14_999)
        assertTrue(failures.isEmpty())
        playback.watch(start + 15_001)
        playback.watch(start + 50_000)
        assertEquals(listOf(video), failures)
        surface(1280, 720)
        assertEquals(Player.STATE_IDLE, player.playbackState)
    }

    @Test
    fun `a mixed playlist can start with an image and wait at the first video`() {
        playback.play(listOf(clip("poster.png", false), video), 0, 0)
        assertTrue(playback.started)
        player.seekTo(1, 0)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        surface(1280, 720)
        assertTrue(playback.started)
        assertEquals(1, playback.index)
    }

    @Test
    fun `a video replacing an image waits for the absent surface`() {
        playback.play(listOf(clip("poster.png", false), video), 0, 0)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        playback.play(listOf(video), 0, 300)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        surface(1280, 720)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
        assertEquals(300L, player.currentPosition)
    }

    @Test
    fun `a still image does not need a video surface`() {
        playback.play(listOf(clip("poster.png", false)), 0, 0)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
    }
}
