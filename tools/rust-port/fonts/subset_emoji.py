"""Create the monochrome chat subset; see assets/fonts/NotoEmoji-README.md."""
import sys
from pathlib import Path
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

# Single-codepoint chat emoji; keep this list shared with the renderer.
CHARS = "❤♥☀☁☕☺☹✌✋✊✨❄❌❗❓✅⭐🌟🌈🌸🍀🍕🍻🎉🎊🎮🏆🏅🏠👀👊👋👌👍👎👏👐💀💔💕💖💗💘💙💚💛💜💝💞💟💡💥💪💯🔥🚀🙏🤔🤗🤘🤙🤝🤞🤟🤡🤣🤤🤦🤨🤩🤪🤫🤬🤭🤯🥰🥳🥺🦀" + "".join(chr(c) for c in range(0x1F600, 0x1F645))
CHARS = "".join(sorted(set(CHARS)))

font = TTFont(sys.argv[1])
print("Source:", font['name'].getDebugName(5))
font = instantiateVariableFont(font, {"wght": 400}, inplace=True)
missing = set(map(ord, CHARS)) - font.getBestCmap().keys()
assert not missing, missing
opts = subset.Options()
opts.hinting = False
opts.layout_features = []  # scalar layout, no ZWJ/ligature shaping
opts.drop_tables += ['GSUB', 'GPOS', 'GDEF', 'STAT', 'DSIG']
opts.name_IDs = ['*']
opts.notdef_outline = True
subsetter = subset.Subsetter(opts)
subsetter.populate(text=CHARS)
subsetter.subset(font)
font.recalcTimestamp = False  # preserve the pinned source timestamp for reproducible output
font.save(sys.argv[2])
Path(sys.argv[2]).with_name('emoji-subset.txt').write_text(CHARS, encoding='utf-8')
print(len(CHARS), "characters,", Path(sys.argv[2]).stat().st_size, "bytes")
