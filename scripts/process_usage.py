"""CMS process counters, with fractional CPU seconds on Linux and macOS."""
import os
from pathlib import Path
import subprocess
import sys


def parse_ps(line):
    rss, cpu = line.split()
    days, _, clock = cpu.rpartition("-")
    parts = [float(part) for part in clock.split(":")]
    if len(parts) not in (2, 3):
        raise ValueError(f"Unknown ps time format: {cpu}")
    seconds = sum(value * 60 ** i for i, value in enumerate(reversed(parts)))
    return int(rss) / 1024, int(days or 0) * 86400 + seconds


def parse_proc(line, ticks, page_size):
    # The comm field can itself contain whitespace and right parentheses.
    fields = line.rsplit(")", 1)[1].split()
    rss = int(fields[21]) * page_size
    cpu = int(fields[11]) + int(fields[12])
    return rss / (1024 * 1024), cpu / ticks


def usage(pid):
    if sys.platform.startswith("linux"):
        return parse_proc(Path(f"/proc/{pid}/stat").read_text(),
                          os.sysconf("SC_CLK_TCK"), os.sysconf("SC_PAGE_SIZE"))
    line = subprocess.check_output(["ps", "-o", "rss=,time=", "-p", str(pid)], text=True)
    return parse_ps(line)
