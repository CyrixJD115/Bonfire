"""Fake Heroic config roots + Wine prefixes for the heroic recording (idempotent)."""
from pathlib import Path
import json, os, shutil

ROOT = Path(__file__).resolve().parent / "tree"


def w(rel, data):
    p = ROOT / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data if isinstance(data, bytes) else (data if isinstance(data, str) else json.dumps(data)).encode())
    return p


def save(prefix_rel, user, rel):
    d = ROOT / prefix_rel / "drive_c" / "users" / user / rel
    d.mkdir(parents=True, exist_ok=True)
    (d / "save.sav").write_bytes(b"BONFIRE")
    (d / "sub").mkdir(exist_ok=True)
    (d / "sub" / "slot1.dat").write_bytes(b"x")
    return d


def main():
    if ROOT.exists():
        os.system(f"chmod -R u+rwx '{ROOT}'")
        shutil.rmtree(ROOT)
    games = ROOT / "Games"
    # Prefixes
    save("Games/Heroic/Prefixes/default/FakeEpic", "steamuser", "AppData/LocalLow/FakeStudio/FakeGame")
    save("Games/Heroic/Prefixes/default/GogGame", "steamuser", "Documents/GogGame")
    save("Games/Heroic/Prefixes/default/Sideload", "user", "Saved Games/Side")
    save("Games/Heroic/Prefixes/default/Amazon", "steamuser", "AppData/Roaming/AmazonGame")
    (ROOT / "Games/Heroic/Prefixes/default/NoSaves/drive_c/users/steamuser").mkdir(parents=True)
    w("Games/Heroic/Prefixes/default/FileSave/drive_c/users/steamuser/AppData/Local/Single/profile.sav", b"1")
    (games / "Heroic" / "Prefixes" / "default" / "Fake Gog Title").mkdir(parents=True)
    (games / "installs" / "FakeEpic").mkdir(parents=True)
    native = ROOT / "home" / ".local" / "share" / "NativeGame" / "saves"
    native.mkdir(parents=True)
    (native / "slot.sav").write_bytes(b"n")
    P = lambda n: str(games / "Heroic" / "Prefixes" / "default" / n)

    cfg = "heroic_full"
    w(f"{cfg}/store_cache/legendary_install_info.json", {
        "fakeepic": {"game": {"title": "Fake Epic Game", "cloud_save_folder": "{AppData}/LocalLow/FakeStudio/FakeGame", "cloud_saves_supported": True}},
        "filesave": {"game": {"title": "File Save", "cloud_save_folder": "%LOCALAPPDATA%/Single/profile.sav", "cloud_saves_supported": True}},
        "nosaves": {"game": {"title": "No Saves Yet", "cloud_save_folder": "{AppData}/Missing", "cloud_saves_supported": True}},
        "notitle": {"game": {"title": "", "cloud_save_folder": None}},
        "listentry": ["not", "a", "dict"],
        "flat": {"title": "Flat Entry Title", "cloud_save_folder": "<winDocuments>/Flat"},
        "nativegame": {"game": {"title": "Native Game", "cloud_save_folder": str(native), "cloud_saves_supported": True}},
    })
    w(f"{cfg}/store_cache/gog_install_info.json", {"goggame": {"game": {"title": "", "cloud_save_folder": None}}})
    w(f"{cfg}/store_cache/gog_library.json", {"library": [{"app_name": "goggame", "title": "Fake Gog Title"}, "junk", {"app_name": "other"}]})
    w(f"{cfg}/store_cache/nile_library.json", {"library": [{"app_name": "amazongame", "title": "Fake Amazon Game"}]})
    w(f"{cfg}/store_cache/nile_install_info.json", "{not json")
    w(f"{cfg}/legendaryConfig/legendary/installed.json", {
        "fakeepic": {"install_path": str(games / "installs" / "FakeEpic"), "save_path": "%APPDATA%/ignored"},
        "amazongame": {"save_path": "%APPDATA%/AmazonGame"},
        "goggame": {"install_path": "/does/not/exist"},
    })
    gc = f"{cfg}/GamesConfig"
    w(f"{gc}/fakeepic.json", {"version": "v0", "explicit": True, "fakeepic": {"appName": "fakeepic", "winePrefix": P("FakeEpic"), "wineVersion": {"type": "proton", "name": "GE-Proton9-20", "bin": "/x/proton"}, "platform": "Windows"}})
    w(f"{gc}/goggame.json", {"goggame": {"appName": "goggame", "winePrefix": P("GogGame") + "  ", "wineVersion": "wine-9.0", "platform": "Windows"}})
    w(f"{gc}/amazongame.json", {"amazongame": {"winePrefix": P("Amazon"), "wineVersion": {"bin": "/usr/bin/wine", "version": "9.1"}}})
    w(f"{gc}/sideload.json", {"sideload": {"appName": "sideload", "winePrefix": P("Sideload"), "platform": "windows", "saveFolder": "Saved Games/Side", "wineVersion": {"version": "8"}}})
    w(f"{gc}/filesave.json", {"filesave": {"appName": "filesave", "winePrefix": P("FileSave")}})
    w(f"{gc}/nosaves.json", {"nosaves": {"appName": "nosaves", "winePrefix": P("NoSaves"), "wineVersion": 42}})
    w(f"{gc}/nativegame.json", {"nativegame": {"appName": "nativegame", "platform": "Linux", "winePrefix": ""}})
    w(f"{gc}/nativenosave.json", {"nativenosave": {"appName": "nativenosave", "platform": "linux"}})
    w(f"{gc}/flat.json", {"flat": {"winePrefix": "~/definitely-missing-prefix-bonfire", "platform": "Windows"}})
    w(f"{gc}/notitle.json", {"notitle": {"appName": "", "winePrefix": P("NoSaves")}})
    w(f"{gc}/broken.json", "{definitely not json")
    w(f"{gc}/empty.json", "")
    w(f"{gc}/list.json", "[1, 2, 3]")
    w(f"{gc}/onlymeta.json", {"version": "1", "explicit": False})
    w(f"{gc}/nonobject.json", {"x": "string-not-object"})
    w(f"{gc}/unicode ゲーム.json", {"ゲーム": {"appName": "ゲーム", "winePrefix": P("GogGame"), "platform": "Windows", "cloud_save_folder": "<winDocuments>/GogGame"}})
    w(f"{gc}/notes.txt", "ignored")
    (ROOT / gc / "dir.json").mkdir()
    locked = w(f"{gc}/locked.json", {"locked": {"appName": "locked"}})
    os.chmod(locked, 0)

    # Minimal / degenerate roots
    (ROOT / "heroic_emptycfg" / "GamesConfig").mkdir(parents=True)
    (ROOT / "heroic_nocfg").mkdir(parents=True)
    w("heroic_filecfg/GamesConfig", "not a dir")
    w("heroic_nocache/GamesConfig/solo.json", {"solo": {"appName": "solo", "winePrefix": P("Sideload"), "cloud_save_folder": "{UserProfile}/Saved Games/Side"}})


if __name__ == "__main__":
    main()
