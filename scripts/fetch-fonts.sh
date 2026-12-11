#!/bin/sh
# Downloads the subtitle and interface fonts into fonts/ from github.com/fonts-archive.
# They are free to use, but each has its maker's own terms: keep them out of git and do not pass
# the package on.
set -eu
cd "$(dirname "$0")/.."
mkdir -p fonts
while read -r repo file; do
    [ -s "fonts/$file" ] && continue
    echo "$file"
    curl -fsSL -o "fonts/$file.part" "https://raw.githubusercontent.com/fonts-archive/$repo/main/$file"
    mv "fonts/$file.part" "fonts/$file"
done <<LIST
Pretendard Pretendard-Regular.otf
Pretendard Pretendard-SemiBold.otf
Pretendard Pretendard-Bold.otf
Pretendard Pretendard-ExtraBold.otf
SUIT SUIT-Bold.otf
GmarketSans GmarketSansMedium.otf
GmarketSans GmarketSansBold.otf
Paperlogy Paperlogy-7Bold.ttf
Paperlogy Paperlogy-9Black.ttf
S-CoreDream SCDreamMedium.otf
S-CoreDream SCDreamExtraBold.otf
NanumSquareNeo NanumSquareNeoEB.otf
NanumGothic NanumGothicBold.otf
NanumMyeongjo NanumMyeongjoBold.otf
MaruBuri MaruBuri-Bold.otf
RIDIBatang RIDIBatang.otf
NanumPen NanumPen.otf
Cafe24Ssurround Cafe24Ssurround.ttf
Cafe24SsurroundAir Cafe24SsurroundAir.otf
BMJUA BMJUA.otf
BMDOHYEON BMDOHYEON.otf
BMHANNAPro BMHANNAPro.otf
BMEULJIRO BMEULJIRO.otf
BMKIRANGHAERANG BMKIRANGHAERANG.otf
Jalnan Jalnan.otf
TmonMonsori TmonMonsori.ttf
Aggro AggroB.otf
CookieRun CookieRun-Bold.otf
Maplestory Maplestory-Bold.otf
DungGeunMo DungGeunMo.otf
TheJamsil TheJamsilBold.otf
LINESeedKR LINESeedKR-Bold.otf
NEXONLv2Gothic NEXONLv2Gothic-Bold.otf
KCCGanpan KCC-Ganpan.otf
GyeonggiTitle GyeonggiTitle-Bold.otf
LIST
# A file that changed upstream, or arrived damaged, stops here.
sha256sum --quiet -c fonts.sha256
