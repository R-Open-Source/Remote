"""Run the PostgreSQL tests against an empty database owned by this process."""

import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.dont_write_bytecode = True
sys.path.insert(
    0, str(Path(os.environ.get("REMOTE_TEST_REIGN", ROOT.parent / "Reign")) / "tests")
)
import pg

with pg.Lab() as db:
    subprocess.run(
        [
            "cargo",
            "test",
            "--locked",
            "-p",
            "remote-server",
            "tests::postgres_lifecycle",
            "--",
            "--ignored",
            "--exact",
        ],
        cwd=ROOT,
        env={**db.process_env, "REMOTE_TEST_DATABASE": db.url()},
        check=True,
    )
    assert (
        db.query("SELECT count(*) FROM pairing_budget WHERE issuer='legacy'") == "257"
    )
