"""用 fontTools 从 Google Fonts 的 Noto Sans SC 生成设置页专用字形。

源文件 https://github.com/google/fonts/blob/main/ofl/notosanssc/NotoSansSC%5Bwght%5D.ttf
在工作区根目录运行 python3 desktop/assets/settings/subset.py /path/to/font.ttf
"""
from hashlib import sha256
from pathlib import Path
import sys
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

here = Path(__file__).resolve().parent
source = Path(sys.argv[1])
if sha256(source.read_bytes()).hexdigest() != "a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da":
    sys.exit("请核对源字体及其授权")
characters = set()
for path in ("desktop/src/settings_ui.rs", "crates/moleruffle-core/src/settings.rs",
             "crates/moleruffle-core/src/server.rs"):
    characters.update(c for c in Path(path).read_text() if ord(c) > 127)
font = TTFont(source, recalcTimestamp=False)
options = subset.Options()
options.name_IDs += [13, 14]
sub = subset.Subsetter(options=options)
sub.populate(text="".join(sorted(characters)))
sub.subset(font)
instantiateVariableFont(font, {"wght": 450}, inplace=True)
for key in (1, 4, 6):
    font["name"].setName("MoleSettingsSC", key, 3, 1, 0x409)
font["name"].setName((here / "OFL.txt").read_text(), 13, 3, 1, 0x409)
font.save(here / "settings-sc.ttf")
missing = [c for c in characters if '\u4e00' <= c <= '\u9fff' and ord(c) not in font.getBestCmap()]
assert not missing, missing
print(len(font.getBestCmap()), "字形映射")
