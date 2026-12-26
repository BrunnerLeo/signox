package org.signox.player

import android.graphics.PixelFormat
import android.graphics.SurfaceTexture
import android.view.SurfaceView
import android.view.TextureView
import android.widget.FrameLayout
import android.widget.ImageView
import androidx.media3.common.Player
import java.io.File
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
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
        playback = Playback(context, stage, ImageView(context), {}, { _, _ -> })
        playback.setRotation(0)
    }

    @After
    fun close() = playback.release()

    private fun surface(width: Int, height: Int) {
        shadowOf(stage.getChildAt(0) as SurfaceView).fakeSurfaceHolder
            .emitSurfaceChanged(PixelFormat.RGBA_8888, width, height)
    }

    @Test
    fun `a cold start prepares video only after the actual surface has a size`() {
        playback.play(listOf(video), 0, 750)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        surface(1280, 0)
        assertEquals(Player.STATE_IDLE, player.playbackState)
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
        playback.stop()
        surface(1280, 720)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        playback.play(listOf(video), 0, 0)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
    }

    @Test
    fun `a still image does not need a video surface`() {
        playback.play(listOf(clip("poster.png", false)), 0, 0)
        assertNotEquals(Player.STATE_IDLE, player.playbackState)
    }
}
