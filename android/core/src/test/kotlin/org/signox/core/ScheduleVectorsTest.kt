package org.signox.core

import java.io.File
import java.time.Instant
import java.time.ZoneId
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The same vectors run against the Rust implementation in the CMS. */
class ScheduleVectorsTest {
    private fun run(name: String): Int {
        val cases = JSONObject(File(System.getenv("SIGNOX_TESTDATA"), name).readText()).getJSONArray("cases").objects()
        for (case in cases) {
            val unplayable = case.optJSONArray("unplayable")?.map { (it as Number).toLong() }.orEmpty()
            val actual = resolve(
                case.getJSONArray("schedules").objects().mapNotNull(Schedule::parse),
                case.longOrNull("default"),
                ZoneId.of(case.getString("tz")),
                Instant.parse(case.getString("now")).toEpochMilli(),
            ) { it !in unplayable }
            val expected = Resolution(
                case.longOrNull("schedule"),
                case.longOrNull("playlist"),
                case.stringOrNull("until")?.let { Instant.parse(it).toEpochMilli() },
            )
            assertEquals(case.getString("name"), expected, actual)
        }
        return cases.size
    }

    @Test
    fun `hand-written vectors`() = assertTrue(run("schedule-vectors.json") >= 24)

    @Test
    fun `generated vectors`() = assertTrue(run("schedule-vectors-generated.json") >= 500)
}
