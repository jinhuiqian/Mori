# SPDX-License-Identifier: GPL-3.0-only
"""Convert the reviewed Material glyphs to Direct2D paths and Android vectors.

Offline asset generation, using fontTools and a local directory containing
materialicons-regular.otf, codepoints and materialicons_license.txt.
Normal Windows and Android builds consume the checked-in files.
"""
import hashlib
from pathlib import Path
import struct
import sys

from fontTools.pens.basePen import BasePen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from shutil import copyfile
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "apps/rust/mori-windows/assets"
LICENSES = ROOT / "assets/native/licenses"
# Names of the original launcher glyphs in atlas.txt, in the same order.
LAUNCHER = """
search search_rounded
close close_rounded
work space_dashboard_outlined
env space_dashboard_rounded
left chevron_left_rounded
right chevron_right_rounded
check check_rounded
edit tune_rounded
eye visibility_off_outlined
back arrow_back_rounded
refresh refresh_rounded
pin push_pin_outlined
unpin push_pin_rounded
copy copy_rounded
paste content_paste_go_rounded
todo event_note_rounded
clip content_paste_rounded
text bookmark_rounded
code code_rounded
doc article_rounded
pdf picture_as_pdf_rounded
folder folder_rounded
file insert_drive_file_outlined
image photo_rounded
table table_chart_rounded
zip folder_zip_rounded
open open_in_new_rounded
more more_horiz_rounded
arrow arrow_drop_down_rounded
terminal terminal_rounded
taskmgr monitor_heart_outlined
delete delete_outline_rounded
add add_rounded
pencil edit_outlined
box check_box_rounded
empty check_box_outline_blank_rounded
translate translate_rounded
save save_outlined
hidden visibility_outlined
restore restore_rounded
dash remove_rounded
star star_rounded
clock schedule_rounded
start play_arrow_rounded
pages web_rounded
phone send_to_mobile_rounded
""".strip().splitlines()


class Outline(BasePen):
    def __init__(self, glyphs, em, baseline, advance):
        super().__init__(glyphs)
        self.baseline = baseline
        self.margin = (em - advance) / 2
        self.unit = 8192 / em
        self.commands = bytearray()

    def point(self, xy):
        x, y = xy
        self.commands.extend(struct.pack("<hh",
            round((x + self.margin) * self.unit),
            round((self.baseline - y) * self.unit)))

    def _moveTo(self, p):
        self.commands.append(1)
        self.point(p)

    def _lineTo(self, p):
        self.commands.append(2)
        self.point(p)

    def _curveToOne(self, a, b, c):
        self.commands.append(3)
        for p in (a, b, c):
            self.point(p)

    def _closePath(self):
        self.commands.append(0)


def windows(source):
    fontfile = source / "materialicons-regular.otf"
    cp = dict(line.split() for line in (source / "codepoints").read_text().splitlines() if line.strip())
    entries = dict(line.split() for line in LAUNCHER)
    for manifest in ("panels.txt", "extra_symbols.txt"):
        for key in (TARGET / manifest).read_text().splitlines():
            if key.startswith("material:"):
                entries[key] = key.split(":")[1]
    records = bytearray()
    with TTFont(fontfile) as font:
        glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
        for key, name in sorted(entries.items()):
            code = cp[name if name in cp else name + "_baseline"]
            glyph = glyphs[cmap[int(code, 16)]]
            pen = Outline(glyphs, font["head"].unitsPerEm, font["hhea"].ascent, glyph.width)
            glyph.draw(pen)
            if not pen.commands or pen.commands[-1] != 0:
                raise ValueError("Incomplete path: " + key)
            records.extend(struct.pack("<BH", len(key), len(pen.commands)))
            records.extend(key.encode("ascii"))
            records.extend(pen.commands)
    (TARGET / "symbols.bin").write_bytes(records)
    LICENSES.mkdir(parents=True, exist_ok=True)
    (LICENSES / "MaterialIcons.txt").write_text(
        "Material Icons by Google, https://github.com/google/material-design-icons\n"
        "Glyphs converted to Direct2D vector outlines for Mori.\n"
        "Creative Commons Attribution 4.0, https://creativecommons.org/licenses/by/4.0/\n\n" +
        (source / "materialicons_license.txt").read_text(encoding="utf-8"), encoding="utf-8", newline="\n")
    print(f"{len(entries)} paths, {len(records)} bytes")


MAIN = ROOT / "apps/android/app/src/main"
NAMES = """
sync_rounded visibility_outlined delete_outline_rounded search_rounded
checklist_rounded content_copy_rounded attach_file_rounded photo_camera_outlined
sell_outlined pending_actions_outlined file_upload_outlined grid_view_rounded
format_list_bulleted_rounded open_in_new_rounded code_rounded drag_indicator_rounded
more_horiz_rounded sync_disabled_rounded tune_rounded save_alt_rounded
share_outlined photo_outlined upload_rounded description_outlined
message_outlined cast_rounded computer_outlined move_to_inbox_outlined
send_rounded close_rounded keyboard_arrow_down_rounded more_vert_baseline
arrow_back_rounded chevron_right_rounded check_rounded settings_outlined
light_mode_rounded dark_mode_rounded brightness_auto_rounded check_circle_rounded
add_task_rounded schedule_rounded visibility_off_outlined checklist_rtl_rounded
task_alt_rounded chevron_left_rounded expand_more_rounded copy_outlined
event_repeat_rounded keyboard_arrow_up_rounded keyboard_rounded folder_open_rounded
pause_circle_outline_rounded notifications_none_rounded edit_outlined add_rounded calendar_today_outlined check_circle_outline_rounded
""".split()


def android(source: Path):
    points = dict(row.split() for row in (source / "codepoints").read_text().splitlines() if row.strip())
    with TTFont(source / "materialicons-regular.otf") as font:
        em = font["head"].unitsPerEm
        glyphs = font.getGlyphSet()
        codes = font.getBestCmap()
        for name in NAMES:
            glyph = glyphs[codes[int(points[name], 16)]]
            pen = SVGPathPen(glyphs)
            glyph.draw(TransformPen(pen, (1, 0, 0, -1, (em - glyph.width) / 2, font["hhea"].ascent)))
            path = pen.getCommands()
            if not path:
                raise ValueError(name)
            xml = f'''<!-- Google Material Icons, CC BY 4.0. Converted to Android paths. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp" android:height="24dp"
    android:viewportWidth="{em}" android:viewportHeight="{em}">
    <path android:fillColor="#FFFFFFFF" android:pathData="{path}" />
</vector>
'''
            (MAIN / f"res/drawable/mori_{name}.xml").write_text(xml, encoding="utf-8", newline="\n")
    folder = MAIN / "assets/licenses"
    folder.mkdir(parents=True, exist_ok=True)
    copyfile(source / "materialicons_license.txt", folder / "MaterialIcons.txt")
    (folder / "MaterialIcons-NOTICE.txt").write_text(
        "Material Icons by Google, https://github.com/google/material-design-icons\n"
        "CC BY 4.0, https://creativecommons.org/licenses/by/4.0/\n"
        "Selected glyphs converted from the SDK font into Android vector paths.\n",
        encoding="utf-8", newline="\n",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Pass the path to the original material_fonts directory.")
    source = Path(sys.argv[1])
    for name, expected in {
        "materialicons-regular.otf": "d9865b671a09d683d13a863089d8825e0f61a37696ce5d7d448bc8023aa62453",
        "codepoints": "e9b6f6afe11baf536baedc5fac5d30e6e45f5fc25bdb12f9f2f4bc27c4db2ae3",
        "materialicons_license.txt": "be698262aecd042c0de6f886cc0af622f8def446462026992cc530275d8a9e74",
    }.items():
        if hashlib.sha256((source / name).read_bytes()).hexdigest() != expected:
            raise SystemExit("Review the new edition before converting " + name)
    windows(source)
    android(source)
