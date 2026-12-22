# Bundled fonts

| File | Source | License |
| --- | --- | --- |
| `YejianKai.ttf` | Subset of [AR PL UKai](https://www.freedesktop.org/wiki/Software/CJKUnifonts/) CN (GB 2312 + CJK punctuation), renamed “Yejian Kai” | Arphic Public License, see `YejianKai-ARPL.txt` |
| `YejianKaiLatin.ttf` | Subset of [LXGW WenKai](https://github.com/lxgw/LxgwWenKai) Medium (Latin + punctuation), renamed “Yejian Kai Latin” | SIL OFL 1.1, see `YejianKaiLatin-OFL.txt` |
| `YejianScript.ttf` | Subset of [Great Vibes](https://github.com/googlefonts/great-vibes) Regular (Latin), renamed “Yejian Script” | SIL OFL 1.1, see `YejianScript-OFL.txt` |
| `YejianSerif-*.otf` | Subset of [Libertinus Serif](https://github.com/alerque/libertinus) (Latin, Greek, Cyrillic, punctuation and mathematics), renamed “Yejian Serif” | SIL OFL 1.1, see `YejianSerif-OFL.txt` |

The two Kai files form one family: Chinese in a classic Kaishu hand from UKai, Latin letters and digits from WenKai. They set the brand capsule (seal, 页间, file name). The script font sets the optional English subtitle. Characters outside the subsets fall back to the system font. The subsets are regenerated from the upstream fonts with `fonttools` `pyftsubset`; these files are the font sources the licenses refer to.
