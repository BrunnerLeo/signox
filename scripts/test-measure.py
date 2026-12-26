#!/usr/bin/env python3
"""A dropped transfer must fail the benchmark, even in a worker thread."""
from http.client import HTTPResponse
from pathlib import Path
import runpy
import sys
from unittest.mock import patch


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
