from dcode_sdk import DcodeDaemon

with DcodeDaemon() as daemon:
    print("ping", daemon.ping())
    print(daemon.slash("/tools")["text"].splitlines()[0])
    print(daemon.prompt("say hi"))
