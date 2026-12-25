import argparse
import contextlib
import json
import os
import re
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time
from urllib import error, request
import xml.etree.ElementTree as ET


def test_server(binary, run_app, probe=None):
    with tempfile.TemporaryDirectory(prefix="mediadeka-test-lidarr-") as work:
        root = Path(work)
        profile = root / "data"
        profile.mkdir(mode=0o700)
        key = secrets.token_hex(16)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        url = f"http://127.0.0.1:{port}/qa"
        config = ET.Element("Config")
        for field, value in {
            "BindAddress": "127.0.0.1", "Port": str(port), "ApiKey": key, "UrlBase": "qa",
            "LaunchBrowser": "False", "AnalyticsEnabled": "False", "UpdateAutomatically": "False",
            "EnableSsl": "False", "AuthenticationMethod": "Forms", "AuthenticationRequired": "Enabled",
        }.items():
            ET.SubElement(config, field).text = value
        ET.ElementTree(config).write(profile / "config.xml", encoding="utf-8")
        env = {"PATH": os.defpath, "HOME": work, "XDG_CONFIG_HOME": work,
               "DOTNET_PROCESSOR_COUNT": "2", "DOTNET_CLI_TELEMETRY_OPTOUT": "1"}
        proc = subprocess.Popen([str(binary.resolve()), "-nobrowser", "-data=" + str(profile)],
                                env=env, cwd=work, stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, start_new_session=True)
        opener = request.build_opener(request.ProxyHandler({}))
        def get(endpoint, token):
            req = request.Request(url + "/api/v1/" + endpoint, headers={"X-Api-Key": token})
            with opener.open(req, timeout=3) as reply:
                return json.load(reply)
        try:
            until = time.monotonic() + 55
            while True:
                if proc.poll() is not None:
                    raise RuntimeError(f"Lidarr exited before startup: {proc.returncode}")
                try:
                    status = get("system/status", key)
                    break
                except (error.URLError, TimeoutError):
                    if time.monotonic() > until:
                        raise RuntimeError("Lidarr did not serve its status in time") from None
                    time.sleep(.2)
            if status["appName"] != "Lidarr" or not status.get("version"):
                raise RuntimeError("Unexpected status identity")
            checked = ["artist", "album", "rootfolder"]
            for route in checked:
                if get(route, key) != []:
                    raise RuntimeError(f"Unexpected data in clean library at {route}")
            try:
                get("trackfile?artistId=1", key)
            except error.HTTPError as exception:
                if exception.code != 404:
                    raise
            else:
                raise RuntimeError("Unknown artist did not return 404")
            try:
                get("artist", secrets.token_hex(16))
            except error.HTTPError as exception:
                if exception.code not in (401, 403):
                    raise
            else:
                raise RuntimeError("Invalid key not rejected")
            print(json.dumps({"lidarr":status["version"], "transport":"real loopback HTTP",
                              "empty_routes":checked, "absent_artist":"404", "invalid_key":"rejected",
                              "application":"not run" if not run_app else "running next"}), flush=True)
            child_env = dict(os.environ, MEDIADEKA_LIDARR_QA_URL=url, MEDIADEKA_LIDARR_QA_KEY=key)
            if probe:
                subprocess.run([str(probe.resolve())], env=child_env, check=True, timeout=60)
            if run_app:
                result = subprocess.run(["cargo", "test", "--lib", "lidarr_disposable_server_contract", "--",
                                "--ignored", "--nocapture"], cwd=Path(__file__).resolve().parents[2],
                               env=child_env, stdout=subprocess.PIPE, text=True, check=True)
                if not re.search(r"test result: ok\. 1 passed; 0 failed", result.stdout):
                    raise RuntimeError("Rust did not execute exactly one live adapter test")
                print("Mediadeka adapter: 1/1", flush=True)
        finally:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Launch an empty, loopback-only Lidarr for acceptance on Linux.")
    parser.add_argument("binary", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--application", action="store_true", help="also exercise the compiled Mediadeka adapter")
    mode.add_argument("--probe", type=Path, help="optionally run a local contract probe instead of the full application test")
    options = parser.parse_args()
    test_server(options.binary, options.application, options.probe)
