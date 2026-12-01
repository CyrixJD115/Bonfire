"""Fake Steam roots/libraries for the steam recording (idempotent; paths are absolute in cases.jsonl)."""
from pathlib import Path
import shutil

ROOT = Path(__file__).resolve().parent / "tree"


def w(rel, data):
    p = ROOT / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data if isinstance(data, bytes) else data.encode())


def acf(appid, name, installdir=None, extra=""):
    return ('"AppState"\n{\n\t"appid"\t\t"%s"\n\t"Universe"\t\t"1"\n\t"name"\t\t"%s"\n'
            '\t"StateFlags"\t\t"4"\n\t"installdir"\t\t"%s"\n%s}\n') % (appid, name, installdir or name, extra)


def main():
    if ROOT.exists():
        shutil.rmtree(ROOT)
    lib2 = ROOT / "lib2"
    lib3 = ROOT / "lib with spaces ünï"
    # Modern libraryfolders.vdf
    w("steam_new/steamapps/libraryfolders.vdf",
      '"libraryfolders"\n{\n\t"0"\n\t{\n\t\t"path"\t\t"%s"\n\t\t"label"\t\t""\n\t\t"apps"\n\t\t{\n\t\t\t"374320"\t\t"123"\n\t\t}\n\t}\n'
      '\t"1"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n\t"2"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n'
      '\t"3"\n\t{\n\t\t"path"\t\t"/does/not/exist"\n\t}\n}\n' % (ROOT / "steam_new", lib2, lib3))
    # Old-style ("1" "path") format
    w("steam_old/steamapps/libraryfolders.vdf",
      '"LibraryFolders"\n{\n\t"TimeNextStatsReport"\t\t"1690000000"\n\t"ContentStatsID"\t\t"-123"\n\t"1"\t\t"%s"\n\t"2"\t\t"/nope"\n}\n' % lib2)
    # CRLF + windows paths + non-UTF-8 byte
    w("steam_win/steamapps/libraryfolders.vdf",
      ('"libraryfolders"\r\n{\r\n\t"0"\r\n\t{\r\n\t\t"path"\t\t"C:\\\\Program Files (x86)\\\\Steam"\r\n\t}\r\n'
       '\t"1"\r\n\t{\r\n\t\t"path"\t\t"%s"\r\n\t}\r\n}\r\n' % lib2).encode() + b'\xff\xfe junk')
    # VDF with no existing paths -> falls back to root
    w("steam_none/steamapps/libraryfolders.vdf", '"libraryfolders"\n{\n\t"0" { "path" "/x/y" }\n}\n')
    # Empty / garbage vdf
    w("steam_empty/steamapps/libraryfolders.vdf", "")
    w("steam_garbage/steamapps/libraryfolders.vdf", b"\x00\x01\x02 not a vdf \xc3\x28")
    # No vdf at all
    (ROOT / "steam_novdf" / "steamapps").mkdir(parents=True)
    # Library content
    w("steam_new/steamapps/appmanifest_374320.acf", acf("374320", "DARK SOULS™ III", "DARK SOULS III"))
    w("steam_new/steamapps/appmanifest_228980.acf", acf("228980", "Steamworks Common Redistributables"))
    w("steam_new/steamapps/appmanifest_1245620.acf", acf("1245620", "ELDEN RING"))
    w("steam_new/steamapps/appmanifest_1493710.acf", acf("1493710", "Proton Experimental"))
    w("lib2/steamapps/appmanifest_620.acf", acf("620", "Portal 2"))
    w("lib2/steamapps/appmanifest_1091500.acf", acf("1091500", "Cyberpunk 2077", extra='\t"UserConfig"\n\t{\n\t\t"name"\t\t"Cyberpunk 2077 (user)"\n\t}\n'))
    w("lib2/steamapps/appmanifest_noid.acf", '"AppState"\n{\n\t"name"\t\t"No Id"\n}\n')
    w("lib2/steamapps/appmanifest_noname.acf", '"AppState"\n{\n\t"appid"\t\t"999"\n}\n')
    w("lib2/steamapps/appmanifest_crlf.acf", acf("4000", "Garry's Mod").replace("\n", "\r\n"))
    w("lib2/steamapps/appmanifest_bad.acf", b'"AppState"\n{\n\t"appid"\t\t"77"\n\t"name"\t\t"Bad \xff\xfe Bytes"\n}\n')
    w("lib2/steamapps/appmanifest_empty.acf", "")
    w("lib2/steamapps/appmanifest_unicode.acf", acf("1145360", "ハデス Hades — Édition"))
    w("lib2/steamapps/notamanifest.acf", acf("1", "Ignored"))
    w("lib2/steamapps/appmanifest_upper.ACF", acf("2", "Upper ext ignored"))
    (lib3 / "steamapps").mkdir(parents=True)
    w("lib with spaces ünï/steamapps/appmanifest_1.acf", acf("1", "Spaced"))
    (ROOT / "dirmanifest" / "steamapps" / "appmanifest_dir.acf").mkdir(parents=True)


if __name__ == "__main__":
    main()
