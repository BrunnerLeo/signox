package org.signox.core

import java.time.DateTimeException
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId
import org.json.JSONException
import org.json.JSONObject

/**
 * Port of `crates/signox-core/src/schedule.rs`. Both implementations run the
 * vectors in `testdata/`; change them together.
 */
class Schedule internal constructor(
    val id: Long,
    val playlistId: Long,
    val priority: Long,
    private val rule: Rule,
) {
    internal sealed interface Rule

    private class Once(val start: LocalDateTime, val end: LocalDateTime) : Rule

    private class Weekly(
        val days: Set<Int>,
        val start: LocalTime,
        val end: LocalTime,
        val from: LocalDate?,
        val until: LocalDate?,
    ) : Rule

    /** Visit the same windows as the server without a list of boxed pairs. */
    internal fun windows(zone: ZoneId, today: LocalDate, visit: (Long, Long) -> Unit) {
        fun emit(start: LocalDateTime, end: LocalDateTime): Boolean {
            // Gaps move forward, repeated times use the first occurrence.
            // A whole window can disappear during a spring transition.
            val startMs = start.atZone(zone).toInstant().toEpochMilli()
            val endMs = end.atZone(zone).toInstant().toEpochMilli()
            if (startMs >= endMs) return false
            visit(startMs, endMs)
            return true
        }
        when (rule) {
            is Once -> emit(rule.start, rule.end)
            is Weekly -> {
                val yesterday = today.minusDays(1)
                val first = rule.from?.let { maxOf(it, yesterday) } ?: yesterday
                // Look through a second week only if a clock gap erased a slot.
                var skipped = false
                for (offset in 0L until 16L) {
                    if (offset == 9L && !skipped) break
                    val day = first.plusDays(offset)
                    if (rule.until != null && day > rule.until) break
                    if (day.dayOfWeek.value !in rule.days) continue
                    val endDay = if (rule.end <= rule.start) day.plusDays(1) else day
                    if (!emit(day.atTime(rule.start), endDay.atTime(rule.end))) skipped = true
                }
            }
        }
    }

    /** Same ordering as Schedule::rank in the CMS. */
    internal fun outranks(start: Long, other: Schedule, otherStart: Long): Boolean = when {
        priority != other.priority -> priority > other.priority
        start != otherStart -> start > otherStart
        else -> id > other.id
    }

    companion object {
        private val TIME = Regex("\\d\\d:\\d\\d")
        private val DATE = Regex("\\d{4}-\\d\\d-\\d\\d")

        private fun time(text: String) = text.also { require(TIME.matches(it)) }.let(LocalTime::parse)

        private fun date(text: String) = text.also { require(DATE.matches(it)) }.let(LocalDate::parse)

        private fun dateTime(text: String): LocalDateTime {
            require(text.length == 16 && text[10] == 'T')
            return date(text.take(10)).atTime(time(text.drop(11)))
        }

        /** Returns null for a schedule that is invalid or not understood. */
        fun parse(json: JSONObject): Schedule? = try {
            val r = json.getJSONObject("rule")
            val rule = when (r.getString("kind")) {
                "once" -> Once(dateTime(r.getString("start")), dateTime(r.getString("end")))
                    .also { require(it.end > it.start) }
                "weekly" -> Weekly(
                    days = r.getJSONArray("days").let { days -> (0 until days.length()).map(days::getInt).toSet() },
                    start = time(r.getString("start_time")),
                    end = time(r.getString("end_time")),
                    from = r.stringOrNull("valid_from")?.let(::date),
                    until = r.stringOrNull("valid_until")?.let(::date),
                ).also { w ->
                    require(w.days.isNotEmpty() && w.days.all { it in 1..7 })
                    require(w.from == null || w.until == null || w.from <= w.until)
                }
                else -> null
            }
            rule?.let { Schedule(json.getLong("id"), json.getLong("playlist_id"), json.getLong("priority"), it) }
        } catch (_: JSONException) {
            null
        } catch (_: DateTimeException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }
    }
}

/** What to show, and until when that answer stays valid. */
data class Resolution(val scheduleId: Long?, val playlistId: Long?, val untilMs: Long?)

/**
 * The highest priority wins; ties go to the window that opened last, then to
 * the highest id. Without an open window the default playlist applies.
 */
fun resolve(
    schedules: List<Schedule>,
    defaultPlaylist: Long?,
    zone: ZoneId,
    nowMs: Long,
    playable: (Long) -> Boolean,
): Resolution {
    val today = Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
    var until: Long? = null
    var best: Schedule? = null
    var bestStart = 0L
    for (schedule in schedules) {
        schedule.windows(zone, today) { start, end ->
            val boundary = if (nowMs < start) start else end
            if (boundary > nowMs) until = minOf(until ?: boundary, boundary)
            if (nowMs in start until end && playable(schedule.playlistId)) {
                val current = best
                if (current == null || schedule.outranks(start, current, bestStart)) {
                    best = schedule
                    bestStart = start
                }
            }
        }
    }
    return Resolution(best?.id, best?.playlistId ?: defaultPlaylist?.takeIf(playable), until)
}
