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

    /** Every window that could contain now or be the next one. */
    internal fun windows(zone: ZoneId, today: LocalDate): List<Pair<Long, Long>> {
        // Skipped local times move forward by the gap, repeated ones use the
        // first occurrence.
        fun instant(local: LocalDateTime) = local.atZone(zone).toInstant().toEpochMilli()
        val all = when (rule) {
            is Once -> listOf(instant(rule.start) to instant(rule.end))
            is Weekly -> {
                val yesterday = today.minusDays(1)
                val first = rule.from?.let { maxOf(it, yesterday) } ?: yesterday
                (0L until 9L).map(first::plusDays)
                    .filter { it.dayOfWeek.value in rule.days && (rule.until == null || it <= rule.until) }
                    .map { day ->
                        val endDay = if (rule.end <= rule.start) day.plusDays(1) else day
                        instant(day.atTime(rule.start)) to instant(endDay.atTime(rule.end))
                    }
            }
        }
        // A window can vanish completely in the gap of a DST change.
        return all.filter { (start, end) -> start < end }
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
        for ((start, end) in schedule.windows(zone, today)) {
            val boundary = if (nowMs < start) start else end
            if (boundary > nowMs) until = minOf(until ?: boundary, boundary)
            if (nowMs in start until end && playable(schedule.playlistId)) {
                val current = best
                val wins = current == null ||
                    compareValuesBy(schedule to start, current to bestStart, { it.first.priority }, { it.second }, { it.first.id }) > 0
                if (wins) {
                    best = schedule
                    bestStart = start
                }
            }
        }
    }
    return Resolution(best?.id, best?.playlistId ?: defaultPlaylist?.takeIf(playable), until)
}
