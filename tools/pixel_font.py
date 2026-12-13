import pathlib
import re
import sys

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from PIL import Image, ImageDraw, ImageFont

root = pathlib.Path(__file__).resolve().parents[1]
package = pathlib.Path(sys.argv[1])
source = '\n'.join(path.read_text(encoding='utf8') for path in (root / 'src').rglob('*.rs'))
names = set(re.findall(r'\bIcon::(\w+)', source))
definitions = (package / 'src/icon.rs').read_text(encoding='utf8')
mapping = {name: int(code, 16) for name, code in re.findall(r"Icon::(\w+) => '\\u\{([0-9a-f]+)\}'", definitions) if name in names}
if missing := names - mapping.keys():
    raise SystemExit(f"Unknown Lucide icons: {sorted(missing)}")
if '--check' in sys.argv[2:]:
    from fontTools.ttLib import TTFont

    with TTFont(root / 'assets/pixel-controls.ttf') as installed:
        cmap = installed.getBestCmap()
        missing = [name for name, code in mapping.items()
                   if code not in cmap or installed['glyf'][cmap[code]].numberOfContours == 0]
    if missing:
        raise SystemExit(f"Missing glyphs: {sorted(missing)}")
    print(f"Verified {len(mapping)} pixel icons")
    sys.exit(0)
font = ImageFont.truetype(str(package / 'lucide.ttf'), 16)
glyphs = {'.notdef': TTGlyphPen(None).glyph()}
for name, code in sorted(mapping.items()):
    image = Image.new('L', (16, 16))
    bounds = font.getbbox(chr(code))
    ImageDraw.Draw(image).text(((16 - bounds[2] + bounds[0]) // 2 - bounds[0], (16 - bounds[3] + bounds[1]) // 2 - bounds[1]), chr(code), font=font, fill=255)
    pen = TTGlyphPen(None)
    for row in range(16):
        column = 0
        while column < 16:
            if image.getpixel((column, row)) < 80:
                column += 1
                continue
            start = column
            while column < 16 and image.getpixel((column, row)) >= 80:
                column += 1
            pen.moveTo((start * 100, (13 - row) * 100))
            pen.lineTo((start * 100, (14 - row) * 100))
            pen.lineTo((column * 100, (14 - row) * 100))
            pen.lineTo((column * 100, (13 - row) * 100))
            pen.closePath()
    glyphs[name] = pen.glyph()
builder = FontBuilder(1600, isTTF=True)
builder.setupGlyphOrder(list(glyphs))
builder.setupCharacterMap({code: name for name, code in mapping.items()})
builder.setupGlyf(glyphs)
builder.setupHorizontalMetrics({name: (1600, 0) for name in glyphs})
builder.setupHorizontalHeader(ascent=1400, descent=-200)
builder.setupNameTable({'familyName': 'codex.rs Pixel Controls', 'styleName': 'Regular', 'uniqueFontIdentifier': 'codex.rs-pixel-1', 'fullName': 'codex.rs Pixel Controls', 'psName': 'CodexRsPixelControls'})
builder.setupOS2(sTypoAscender=1400, sTypoDescender=-200, usWinAscent=1400, usWinDescent=200)
builder.setupPost()
builder.setupMaxp()
(root / 'assets').mkdir(exist_ok=True)
builder.save(root / 'assets/pixel-controls.ttf')
print(f'Generated {len(mapping)} pixel icons')
