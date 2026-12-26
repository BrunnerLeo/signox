#!/usr/bin/env python3
"""Distribution should fail closed for missing or unreviewed notices."""
import unittest
from license_policy import android_notices, check_license


class Licenses(unittest.TestCase):
    def test_expression(self):
        check_license("a", "MIT/Apache-2.0")
        for value in ("GPL-3.0", "MIT AND GPL-3.0-only", "MIT AND", None):
            with self.assertRaises(ValueError):
                check_license("unreviewed", value)

    def test_android_tree(self):
        report = "releaseRuntimeClasspath - runtime\n+--- com.google.guava:guava:1 -> 2\n"
        self.assertEqual(android_notices(report + r"|    \--- org.jspecify:jspecify:1"), ["Guava", "JSpecify"])
        for new in ("org.new:lib:1", "com.google.guava:extra:2", "org.jetbrains:annotations:1 FAILED", "project :other"):
            with self.assertRaises(ValueError):
                android_notices(report + r"|    \--- " + new)
        with self.assertRaises(ValueError):
            android_notices("releaseRuntimeClasspath - build failed")


if __name__ == "__main__":
    unittest.main()
