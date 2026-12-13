#!/bin/sh
# Downloads the subtitle and interface fonts into fonts/ from github.com/fonts-archive and
# github.com/google/fonts.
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
# Open fonts from Google Fonts, at one revision.
while read -r path; do
    file=${path##*/}
    [ -s "fonts/$file" ] && continue
    echo "$file"
    curl -fsSL -o "fonts/$file.part" "https://raw.githubusercontent.com/google/fonts/97b86ff6f36da243cc5de16185f9e82eebec2970/$path"
    mv "fonts/$file.part" "fonts/$file"
done <<LIST
ofl/blackhansans/BlackHanSans-Regular.ttf
ofl/gugi/Gugi-Regular.ttf
ofl/songmyung/SongMyung-Regular.ttf
ofl/eastseadokdo/EastSeaDokdo-Regular.ttf
ofl/gaegu/Gaegu-Bold.ttf
ofl/singleday/SingleDay-Regular.ttf
ofl/yeonsung/YeonSung-Regular.ttf
ofl/poorstory/PoorStory-Regular.ttf
ofl/gowundodum/GowunDodum-Regular.ttf
ofl/anton/Anton-Regular.ttf
ofl/bebasneue/BebasNeue-Regular.ttf
ofl/poppins/Poppins-Bold.ttf
ofl/archivoblack/ArchivoBlack-Regular.ttf
ofl/alfaslabone/AlfaSlabOne-Regular.ttf
ofl/abrilfatface/AbrilFatface-Regular.ttf
ofl/bangers/Bangers-Regular.ttf
ofl/lobster/Lobster-Regular.ttf
ofl/pacifico/Pacifico-Regular.ttf
apache/permanentmarker/PermanentMarker-Regular.ttf
ofl/pressstart2p/PressStart2P-Regular.ttf
ofl/creepster/Creepster-Regular.ttf
LIST
# A file that changed upstream, or arrived damaged, stops here.
sha256sum --quiet -c fonts.sha256
