"""Expand the Android dictionary for the Windows read-only mapping."""
import gzip
import shutil
import sys
from pathlib import Path

source, destination = map(Path, sys.argv[1:])
temporary = destination.with_suffix(".tmp")
try:
    with gzip.open(source, "rb") as compressed, temporary.open("wb") as output:
        shutil.copyfileobj(compressed, output)
    temporary.replace(destination)
finally:
    temporary.unlink(missing_ok=True)
