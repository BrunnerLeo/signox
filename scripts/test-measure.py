#!/usr/bin/env python3
"""A dropped transfer must fail the benchmark, even in a worker thread."""
from http.client import HTTPResponse
from pathlib import Path
import runpy
import sys
from unittest.mock import patch
from process_usage import parse_proc, parse_ps, usage
import os


assert parse_ps("2048 00:00:01") == (2, 1)
assert parse_ps("4096 1-02:03:04") == (4, 93784)
assert parse_ps("3072 0:01.04") == (3, 1.04)
fields = ["S"] + ["0"] * 21
fields[11], fields[12], fields[21] = "6", "11", "512"
assert parse_proc("42 (name ) test) " + " ".join(fields), 100, 4096) == (2, 0.17)
assert usage(os.getpid())[0] > 0
print("Process memory and CPU counters passed")

readinto = HTTPResponse.readinto


def interrupted(response, buffer):
    if response.getheader("content-type", "").startswith("video/"):
        raise ConnectionResetError("simulated video interruption")
    return readinto(response, buffer)


script = str(Path(__file__).with_name("measure.py"))
with patch.object(HTTPResponse, "readinto", interrupted), patch.object(sys, "argv", [script, "1"]):
    try:
        runpy.run_path(script, run_name="__main__")
    except ConnectionResetError as error:
        if str(error) != "simulated video interruption":
            raise
        print("Interrupted download correctly aborted the measurement")
    else:
        sys.exit("Failed transfer counted as a successful download")
