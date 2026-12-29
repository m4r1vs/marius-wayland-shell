"""Writes the emoji for the picker: EMOJI-TEST ANNOTATIONS DERIVED > lines of emoji, name and keywords.

In the order that Unicode recommends for keyboards, without the variants of skin tones.
"""
import re
import sys
import xml.etree.ElementTree as ET

keywords = {}
for path in sys.argv[2:]:
    for a in ET.parse(path).iter("annotation"):
        if a.get("type") != "tts":
            keywords[a.get("cp")] = a.text.replace(" | ", " ")

line = re.compile(r"^([0-9A-F ]+?) *; fully-qualified *# \S+ E[\d.]+ (.+)$")
tones = {chr(c) for c in range(0x1F3FB, 0x1F400)}
count = 0
for text in open(sys.argv[1], encoding="utf-8"):
    found = line.match(text)
    if not found:
        continue
    emoji = "".join(chr(int(c, 16)) for c in found[1].split())
    if tones & set(emoji):
        continue
    words = keywords.get(emoji.replace("\ufe0f", ""), "")
    print(emoji, found[2], words, sep="\t")
    count += 1
assert count > 1800, count
