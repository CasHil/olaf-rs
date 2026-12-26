"""Date every committed file in a copy of the tree by its contents.

Zig's cache compares dates, and a copy made for another commit has other dates
although most files are the same.

    rust/ci/date_by_content.py <repository> <copy>
"""
import os
import subprocess
import sys


def committed_files(repository):
    command = ["git", "-C", repository, "ls-tree", "-r", "-z", "HEAD"]
    listing = subprocess.run(command, check=True, capture_output=True, text=True).stdout
    for entry in listing.split("\0")[:-1]:
        details, path = entry.split("\t", 1)
        _, kind, object_id = details.split()
        if kind == "blob":
            yield path, object_id


def main(repository, copy):
    for path, object_id in committed_files(repository):
        seconds = int(object_id[:7], 16)
        os.utime(os.path.join(copy, path), (seconds, seconds), follow_symlinks=False)


if __name__ == "__main__":
    main(*sys.argv[1:])
