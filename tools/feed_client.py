"""A stand-in for Counter-Strike 2 or Dota 2: sends what they send in a short match, to try the lights without them.
Usage: python tools/feed_client.py [cs2|dota2] [seconds for each step]"""
import json
import sys
import time
import urllib.request

PORT = 47913
IDS = {"cs2": 730, "dota2": 570}


def cs(round_: dict | None = None, **state: int) -> dict:
    base = {"health": 100, "armor": 100, "flashed": 0, "burning": 0}
    return {"map": {"phase": "live"}, "round": {"phase": "live", **(round_ or {})}, "player": {"steamid": "1", "team": "CT", "activity": "playing", "state": {**base, **state}}}


def dota(**hero: int | bool) -> dict:
    return {"map": {"game_state": "DOTA_GAMERULES_STATE_GAME_IN_PROGRESS", "paused": False}, "hero": {"alive": True, "health_percent": 100, "mana_percent": 100, **hero}}


STEPS = {
    "cs2": [("full health", cs()), ("half health", cs(health=50)), ("flashed", cs(health=50, flashed=255)), ("on fire", cs(health=40, burning=255)), ("nearly dead", cs(health=10)),
            ("bomb planted", cs({"bomb": "planted"})), ("round won", cs({"phase": "over", "win_team": "CT", "bomb": "defused"})), ("menu", {"player": {"activity": "menu"}})],
    "dota2": [("full health", dota()), ("half health", dota(health_percent=50, mana_percent=60)), ("nearly dead", dota(health_percent=10)), ("dead", dota(alive=False, health_percent=0)), ("menu", {})],
}


def main() -> None:
    game = next((a for a in sys.argv[1:] if a in IDS), "cs2")
    wait = next((float(a) for a in sys.argv[1:] if a.replace(".", "", 1).isdigit()), 2.0)
    for name, state in STEPS[game]:
        body = json.dumps({"provider": {"name": game, "appid": IDS[game], "steamid": "1"}, **state}).encode()
        answer = urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{PORT}/{game}", body, {"Content-Type": "application/json"}), timeout=5)
        print(f"{name}: {answer.status}")
        time.sleep(wait)


if __name__ == "__main__":
    main()
