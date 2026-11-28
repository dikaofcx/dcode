# Python SDK

Stdlib-only client for `dcode-daemon`.

```bash
pip install -e sdk/python   # or add this directory to PYTHONPATH
python sdk/python/example.py
```

```python
from dcode_sdk import DcodeDaemon

with DcodeDaemon() as daemon:
    print(daemon.prompt("summarize this repo"))
```

Set `DCODE_DAEMON` if the binary is not on `PATH`. The daemon denies write and
shell tools unless `DCODE_AUTO_APPROVE=1` is set.
