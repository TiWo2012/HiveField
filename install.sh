#!/bin/sh
# hiveField installer — downloads and installs a hiveField Terminal release
# from GitHub (https://github.com/TiWo2012/HiveField) into a user-local bin
# directory.
#
# Usage (piped straight into sh, no clone needed):
#
#   curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
#
# Environment overrides (also honored by the app's built-in updater, see
# crates/hivefield-app/src/updater.rs — the two MUST agree on the install location):
#
#   HF_VERSION      release tag to install, e.g. "v0.2.0" or "0.2.0"
#                   (default: the latest release)
#   HF_INSTALL_DIR  directory to install into
#                   (default: $HOME/.local/bin, created if missing)
#   HF_DEMO_DIR     demo project directory
#                   (default: the app data dir + dev.hivefield.terminal/demo)
#   HF_NO_DEMO      set to 1 to skip the demo project and launcher
#
# On Linux the installer also registers a .desktop menu entry (and app
# icon) under $XDG_DATA_HOME (default ~/.local/share) so hiveField shows up
# in the application launcher — see install_desktop_entry(). The project
# icon ships inside this script (install_bundled_icon), so the entry gets a
# real icon even when the release asset is a bare binary or an older release
# without one. On macOS it registers a minimal .app bundle in ~/Applications
# (Launchpad/Spotlight) — see install_app_bundle(). Both are best-effort and
# rewritten on every install/update.
#
# Both platforms also get a "hiveField Demo" launcher pointing at
# `hivefield --demo`: it opens a throwaway sample project (README.md,
# todo.txt) so a fresh install can be tried without touching real repositories.
#
# Prints where the binary was installed. Exits non-zero on any failure.
set -e

REPO="TiWo2012/HiveField"
BIN_NAME="hivefield"
# Reverse-DNS application id: Wayland app_id, X11 WM_CLASS class, and the
# basename of the desktop entry. Must match the macOS bundle identifier and
# crates/hivefield-app/src/config.rs.
APP_ID="dev.hivefield.terminal"

say() { printf '%s\n' "$*"; }
die() { say "error: $*" >&2; exit 1; }

# Resolve the install directory. Must mirror updater.rs `install_dir()`.
install_dir() {
    if [ -n "${HF_INSTALL_DIR:-}" ]; then
        printf '%s' "$HF_INSTALL_DIR"
    elif [ -n "${HOME:-}" ]; then
        printf '%s' "$HOME/.local/bin"
    else
        die "HOME is not set; set HF_INSTALL_DIR to choose an install location"
    fi
}

# Write the project icon that is bundled inside this script to $1. The blob
# is assets/icons/128x128.png (base64), so no network access or release
# asset is needed; it is the fallback when the release ships no hivefield.png.
# Only used on Linux (the .desktop entry), where `base64 -d` is available.
install_bundled_icon() {
    command -v base64 >/dev/null 2>&1 || return 1
    base64 -d > "$1" <<'HIVEIELD_ICON_PNG'
iVBORw0KGgoAAAANSUhEUgAAAIAAAACACAYAAADDPmHLAAAh6ElEQVR42u1dB3gU95V/MzvbpUUd
RAcLhAA1QIjecaE4thPsz/a5kMTxuSW5851z3935sC938eVLvruLc04uzsW9JMFxxdimCbBNL5IA
ARIGRFdvq+07c++92V3trjoSIO3u+Bszmp3+3v/V33t/CfphWbhwoZSWlqasX7/e69+Xm7twLIA4
UxTFmSAK2QII+DekAigWAEEjCAIoEFtoEXBVFPoaCn4/oRk3avDvStxZKsvyPgfI+06W7DjrP37N
mjWa6upqYceOHZ7+uPdVL/QgSHSZnpz+zs5enKnRaO4URFiF9M0TRY2Z3svr9eDq5X8VWfa9bGxp
Rwz8aIIogkYj4arhf3EXIBNY8ZuVKDJswO/4wZEjRSf9pyANxOCBd50YYJ24Zk2Z4L9xTs6S1RpJ
fEoQxOX04C6XC5xOO/7rlL0eD9Jcxvso/iEvxEjd5aKoX0hQUHoqGkkSdDq9qNcbQafT8UBSFHmz
16O8WFq6dUPbQJyMX/d5+ZozAIl7v+jJy1u8AkTNv2ol7XQkNNhsVnA47B58SAE5VhTUJUbSvnAD
SktcFfyOMg4uxWAwSiZTHCBjgNvjOeCRPeuOFhdtDKfNtWCAgLjJyl88Rg+al7Ra7UqPxw3Wlmav
0+kg8a4hmRUj+rVjBvwfqQmvXm+AuHgL8oEW3G73p07wPnH8cFFluFruFwbwXZTFfXbeku9rNeJL
oijpmpsbvA67jR4MjToxRqHrygwyDTSvwWgCiyVRI8sel8crP15avO0P4TTrEwMEi5Xc/CWv63WG
B+32VmhpbvKg2JfIaIktN5AR0KhGMeCJtwyRjEYzOF2O10sOb3u4pypB6AnxMzPnxBtNxs1ojBQ2
NdZ7bLZWjWq0xkT9gFEN+I/JZPYOSUiS0PjeY7fZbz55cldLd0wgdEf8SZMKko0my25J0k2or691
OR12nRgb9QNyQW8L9AajKykpRedxu8udTuvssrI99V0xgdiZzm8b+ZbdGo12Ql1ttcsVI/6AXog2
RCOiFaqFiXp93G6iIdGSaNpTCSD4Lci8/KV7JK2usL62Gg1NpzZm6A0eA1Gr1buSU9J0brdrT/Hh
rbPDadupBCBXz2/wkc5vQLHvdsWID4MqoigC0kxHKhtpOAtp+VowbYMXTbje37hxo5dcPYPe8CwZ
fHa7TRsT+4MzrIx2ALqHXo/ZHD8tOXXUhaJtnx4kGldWVsodqIB1IoUS8zHII4iacpT5usaGeiVm
6g96D0FJSEwSMGjnstu8E48fL6r00zpEBVBsXw1EazjIQ35+LG4fGcKAaEk01Rs0LwXTOsAA/qhR
bu6ilRTepQgfB3ligz8iVAHRkmhKtKX8DdHa7xUIwdZh3rRlB3Bjel1tFeWlNbHPF1HKwJucMlSD
mYQDxYc2F/hpLpJRQBuU0qWsHiV2KLYf+2ARZwtoiLZaSZqRk7N0Fe0i2ouE5GF3QBJ/SCldyurF
XL7IdA2JtkRjjST8kPYR7QU/kker056wtbZAq7UFYgmeyE0cmePiwWSOxziBexIhi5jSGo14FyF5
CMwBMcMvksUA01iFm2nuDHgBgiisIhgXIXmixfKn9/R9CIimdyYaE60Jt8n7CL2rkbRHbTabGY0E
wqEJ0fEhPNDa2sp/m81mBmBGA1gVM4YKIokETB1b7bJnqqQoUiGhdwnAKUSB9UfExygnxMdbYM29
a3nfxo/fg5aWZkygaCOeCUjEE63j4uLjdB4olERJmcnQbUTvRo0oxPUnz74Ai5cv4r+zc6fDs888
EU2BIeZzqtlAeS/mkDhUoduR//Kk/9KGpUPutBlQW9PCa07+DEgdms6/RcMgIFoTzfFlcxC6DWMJ
a864/SiATpGYr6m6AseOlADqQV7LjpZATfWVqFABvi8hEM2R2ceIGBpMZW5Qoic2LiNg4mfPPQNX
Ll+Ay7jStg9lGy2lJ6AOekiV8JXjKUAQLZk/VQrooLG+LuAF0LbeYIimkjVBkVnqWySKAkRbrR69
r6RV6+9ooe1o/AaU8JOiNfDnQ1IHbUNUporFaHx3USMy1VHt80rbvC/qqlA7gYVHLMeT04uEtjXZ
OS4u6TS80jbto98EMbpEohg1ok5CzLzdzYSesnAC/PiNByEh3cIrbdM++o2OoWOjxSOQokHcY9kk
OBqdMGpKOtz22AKYdutk9ITR7atWjcCxuSPgiZfvg0Ofl8Fnv90J549dBkOcHqWDBLJXjjHAYCU8
lUpZG2yQMDQeVj61CBbcOwNMQww40p0ggxsapTN8rKPVgaJQCwWrp8KUBRmw890DsPXV3dBY1cLH
Eyw+UhlBmDbjZsVmjRwgCOlwEt/2ZgdIeglm3ZkLt/xgHqSNS8Z9doyDqwEfcoP08aoEcLZ4A/sQ
GQVGixGqz9TBFy9/BXs+KAGP04P71DiBIiuRAwzBNWIYgPvraARwtiKuwe1lnb7iiQWQUTCG9brb
4WbmIALqDFrQmXRwbPspPnfKogxw2VxYV9d2jJaOMWrh1P5K2PjSTji2owI0Wg3ozTqEVyqDOm4Q
cQwQ0PPWUD1PsU3a5yeqRtLwSL7yTQ188buvYO9HpXx+4bdy4JZH58Gwm1JZcng93sA5ZAuQvxRJ
9kHEMIBfz9uaHKznl66dHaTnHQFfl+x50xAj2wM73t4PRa/vgeYaK++jhax/S2ocLH5oFiy8vwDi
Ek28TwmKj/uvGQn2waBngN7oeRqtNJIPbjyGI/hLuHjiChjiDRj+1QQIxxIE1YajxQEjJg1DCTIf
pq+YwvdhCRJh9sGgZYDe6nnS4+V7z6IO3wHHv/qGgz6k+xWv3C78S26/gIxAtoDH5YWseTfhtRfC
xMKxfN1Isg8GJQP0Rc8TsxjjezZKA9IFpQER9UbaB354Jt2LVY0i90veYlAxQH/oeSJYe4IIgbCv
yhRKu/vS/hthH/jzVE4XI7XAoNeBze4EI0oeCRm8rxImmAE06cNves6NUCj3AINDcdwePyCNOnqu
eXdPg4f+4w7IuzkLRzRWMNncIXqe9PP+T47AG//wEez/uJSZ2WBW9X/4B6PfKB/udtpwRLuQ2Bpe
g4eX/xw9qgw36vmjReVwdHsFShI9jJo8DLRoe5BEYpgZqge6f9a8DMhbnsX2xPljV1idkKpo35ej
6yylhNeSJAW+syIPVi/PhlNnLsGcgglQh8xtd7j49z7xAJ6MjSNAi+uAY4BA3B4JTB+Q9PwDL9wO
ix4s5I9Ohpp/mJCeN8QZUBefg7ef/QQ2//5rVAcOMNKoD4zs0PIo+sHtaMVzzZBZuBLSRmdBU/U5
ZKgWFPk6X1lcKCOQKNYjM7XUWtmYPFN8AVJGJkJ6RiofQ0YnLfS8pgQj5KNqItuhsboFLp2s8tkN
UrdMQETVoI0zKh1h6qIHls6bBGZkoKZmK7zz7tNQc+EKHDl+EVHNChXzRB4D0Kj3osi0NdphROZQ
uOfZFfCtv1kCiZiwIUnABOWPpAFzgglqztXD+z/fBH/BtaayHkxooRPzkCHWURNmt8vOLz9mylyY
fstaGJM9H4aOnYrrFCSimxmBJAIzQjuxqbBNQExH9sU+lDZ1Fxr4OZNGJIAXDUeWNriSQZo6Oglm
rs6G9AlpfHwtPh+dr6aiO0Yqy/hsyYkGsMRJONI9MG50Kny5rxyWLZgK07NGwQu/+gh+/MhSPGYI
7D54Gswm/dWpgyAGkAaSyHc7yKXSw8onF7bT82ym47sS4UnPb3hxe4ieJ8J0pG+x2wmqDCcTOG1M
FkyatRqGjc/BUa2BK6fVQNCwcdkwc9WjMHrybDix5xOorjyOIl2LBNODCp1qYwL6jw1K3P7qjweh
dOvJdvYBPSt5KrQE5xe2/GEXGpdOlgbh0sn/lxZBel7S+/g+NMrrG61w2+IcOHT4NG7bYPmCbFQL
0+Hz7UehGaVhX22Cq5YAgbbvajNjXq9Wgqj9bLyQOMwCT73yAMxYOZX1Lo0ktrivWs/LqJ+tEJc0
DHIW3Q3ZC+/Be4wFax2igr96H0q3vwvnj+9BtdEI8XhM6qhMGDFhOjJZCjTXXUJi1uKI1V69fYDP
zullJOSUBRNg8vwMOIouow2lWbgIF3wqQIeuqiy7IWvCCEgcYoKmFjt8/9Hb4P9e28Lf6YFvzwUj
fov9h8/C0fLLbBj2mgH6qgLIMsW+M5A+fCTED0kAbEzIBht2EL0qJqAPRAGcZd+bA7MxqNNwuZmJ
TV9Fiy5Vb/U8PYLLYcNzDTCx4DaYtvwhSL8pD4M2Njh1cDMc/OI1uPxNMd5Dx+dUV5bBpVOHebQn
pI1ClZANw/F4+p3Uggtb40pXYx8o9K3UgUGSYfiEVLDW2zluQMwTTji6VqvNA8PSLPDLf7kb3nxv
F8wvzITC6RPgZ//5IaxYmgfTZ2QAYIn3m3/ZD5Xn68Cg6xsDSH1xJbz4wfxiV5blPht/NJppRGnY
ylV9+vpLTRx18/vzJO7pN9kjtzufKO9xkggWWZxnFq6A5OEZLP7Ple1C8b4B6i5WsGjXmywB8U7b
jtYmOLzlTTiHEmHSrFUwPGMa5C65D0ZOmgkn926ECyf3M35M0hsDks9vuCn4LGpwSAcndp2GCgwQ
cfwAo5MJKNUodkDvRO9miNN1OUjIDqhtcMN7nxbjvy3wwHfmwNHiCvQAmuDWRRj3kGQ4fBRd4vQ8
iDOfYXUB1xsPQKO9qakR14ag3oOq2wZ9wKcRU6muHbBuI13/q7VvcuiV9GuXet7jYl2fMjLTR8B8
lCwS1CLBT+79FC6ePMDH6oxxvoBQsG738rGk9xsun4HdH/4aRkycwV5CyogJUHj7YzD61GxmoNoL
J5mBSDp0ZR/sfOcAnNh9Bp5+Zy0/OxGf342P69wL0BLTN1jhhV9vguHIPB9tOgZX6hwwOSsTWt1x
sP6TGii/hFLRoGfp0tdaXqkvbUmvRf26nx1EDelPF0f56APy6Agjvl/PO23NrMMnFtwKY6bOQ0mS
AC2ow08d2gyni7ejOiC3z8RMqnQ2Ynx2jIRqg+5//vheqDpzFMbnLYaMactgVNYstOwnQeXRr6B8
3+fQ0nCFXUn/MwRGsFdlYnpmenZ6BzHF3KY6ulGR/AwoLRLR2G1EtfF3P30f1j7yGOTMKoB3ttj5
HRrrLsD2LRsDdldfjEBpIENW6eMSI3icMucAwpnFjXqeRPKkwlWQMWM5WJKHo/XdjATaCOX7P0ND
7jLo9Cg5sI26SiQlTGWI/uEb+IiKIvskBZ6D1TPHd38MF8v3sy1B7iNJhfSb8tmWOF26PfAMIUYi
/YeuqKTXqNHV3qtodoe1WK+gRZG/c+tGGJ+Rifu9UHX5Epz+poLL22myiL5GBaXedqMO8a2vddxA
UTr+eFTehR9g+IRpMHnOHZA8IoP/vnBiP4vpmvPHWUT79Xz4qCer3uNyoli2q64XEhC76OE1vCE2
Dt2HrmFrrkfD8VXVPkBmS78pF/KXP8B2RtmuD+HKmSOsQtqF55S+FR34ijfgwrmzUHn2m8B3JwOu
P4jfKwagGxtNJoqgs9qnZkNUZ39jWqC6YEjKCChc/Ri6U1qov3waTuKoJ7FNI5j0PITpeb+tQL8T
QeOT0mHBPT/h/Xs/+S201FMiJ4Et/XD7QI0J6FD/l8PXF/8b1UEhZM5cgR7DaH6Gord+Ck21F9lT
uBaZQC1OFqXzDTbV/uy/mdeknlTTY79ZbqgwcvQ43qYRZMe6unOVp29UPpN1NRGL/PUv//wLsLXU
g54I34GeV11DzO2jrSChATft5odg1u2PY0xgKP8+seAW2PPxb+DozveQuZxgIMnBNoEcMlePVmfk
YX32yJdQffYYM1Bc4lDVblDkaz1xFNwgVLCaisSm0XDeT3AahR43wA1s8cAegygywSjEqzfG+wim
hBxHzEp62uNxwrichTD3rh/hCM5D8Y9IoGZVBZgThsKtjzwPU+Z/G77+y3/BmdIdKGLRT0bDUVUL
ofYB3YvuSfduMwKFyIaFM8QaU8YhAIob2VFGaPMEBEETIE4Ik6DRZGtuxAjfJJh9x1OQNWclSgCC
gbuZaKy3OZmDIBC3jFHAHFjzk1fh+K5P2RWsOX8CbYB4vn5oAEjmfYH0uRAldQEUP28fvR4oVW7h
xFfVxMyVj8L0W78LZgyrEuHrLp5noposqTi6XSougA1anPASc+5EzKkLVsJN+YvhwGevwKHNr7PB
GB4FjJSGCmKPoVi8+rldGfBTp1BsIHfxvbDsoSd5pBPxKw5uguKtb3MouO5ShRrMCdKtqjRBdYeh
Zjpn2cNP8jXoWpE6Z4LYEwPEgxa/fyXrHwZDFygSb2i0ofrnxWW3QhUabuTfe1wOzgSqGkzpUNKR
7ne2qteI5AlvpZ701ElKSeP35xZraPzV19YMbOCj0qarOQ7jcw0pUEQjn0Z54tCxPhdd6DQqKYht
hl+kttCReiJOjTg7pd/ok1AfDhYJEBxQolE9ec63OGhD/j4Zhl63u/NgltKf86wPUgagj+N0OuHs
6YrAh+pL3v9G9sjFqVUx4meCsdlz1FCr2w2xpQcSIJzYg7JuXmlzCykr57f8Y0sU9AdoBwWPET4K
GKA/9LfQzTVjLWI6gHOLYlu8AHgeAhBvxIgT2nIA/iZQV5OJVOSgaKcQY4BuevA6GROo9h1WsXAN
TVjI4HRf/8Hju6GHcgRmn18flhmELsPeasKLzqVrxCRANws1Wc6YmAXLblmN5UaJOPIVxLbr4L47
CiAnazgQluN6hg14Fm3M6JUUvQtbXvsf9gCMcQY1jdoFhk5FOst8LOEL6Fy6Bl2rr5jHiLQBeOSj
mzhzznyYOXsRVrC0wNy8RLh5zjB45O9fhfvvnA5Fu8oQ41aHI0oPVTW2ayjzQ+P0JLop4vfl+l8y
SMSfDCKN5LQ7AinitnQrMo3RwIx6dGfXyaBI0gliX8X+6LHjsPX6HEjAVLytaheUHTsEGTMzIX/q
GHjr/V1Y4KiK3oR4CSzxOhUm3Z/RPh613g4ykwoTzmRJxmLNSvjkpadg/c/XwsWKUh7hlAegUU4r
bdO+i+UlfAwdS+fQuR0Rn20LJQhppESrCsAXnzQ5h0fNqtkmeOCOHNh18CzUnLgA31lVAOWnr4DJ
V9FKcGejQdNP30sJ5OEJ4EFADae9xWeAiiHHEYEpK2hEoCgBOf707/fC579fB62NVVxKRitt074/
/exePoaOpXPo3FAcoSo16F50T4krh2RfWlgZEAEvIWi9pirA33CZdP6YdB2MSMF56BLGQ1pyPHyy
6TB898EloNNq2BMYMSwRLlU1IIRMCJRVK32rI2PxTmKb4vvz7/77EEiY1gfSDAZ60iZjBHH70KbX
oeLAJoZzQRgkTK81tDMY/TUHhCEkJhiLNYUECaN7e71ufhYYALPtEMMG21oaYsxuGKFPKoAyZqcq
ToIkuPg+BrMBFs+dDBu2HMavrYV5MydCSdl5eObxFTj6DegVYOGlKIDSR3gU4fOakWBEuEas3ElK
Hw+Fq/4a0T4/Rhz/RM78UTGIIGrCjDwvM4bJksQp3q1vPAdb33yOt2lfZzhCuhZdM2XkRL4H3Yvu
SfemZ6Bn0VwjPGBvloSEZEhJHYprGiSnpHYMVO1XCYDwmmMle+EXWEy5IPtRGJc3FlYuyYU/f7wX
KkrPwINr5sF9j/8GqutaUQXowIEuoUHfCzSrIHRsa3FzZwkuVRzCCuHjCPVaBBnTl2MVTwHX91Ue
+xolwmc8qgkWLqBLF4rd9waKP/0Yw2BEcKDmgFLCyByW5HQVFj51LkuR5tpLAVg4VSKFw8JD7MTr
FAeh501MTkHEsC6AIbSjW+5ACSV0YXVJfbXD6IbVtY2w9m/fgH975nYozB8HkzLSsbRpP9x/1zy2
/r/39FuIb5d6SXzVwJO9bZ28Q2pqKFWNmD065sTeDWjcHQgUhkxE8Uy1gIHCEHtQYUgI0NPb4RSr
dCf1HDNkzb6dC0PiUdw7Whu5yqh8PxaG1KuFIf5nCAs4cx0DPbsKL78+fX/OIXTcD1zh8jmutBKv
bSiYbkJ16icqquCu778MmeOHghMzbftLLsPLb+9FTwHr+Yz6kKrabpr4q0hk/HhUa0dVwf7SMNH3
UUOw+6DqdjtW+JJuP1e2J1Aalrf0r1AqFKqlYeUHmGMlvSGkti/cgPI4HUwwhn77SsNkHEVURRxc
GtZ5zYHAEUQqa6OuZfQO6jMLcK0nJ/CDd3qTuJP6J/CCFj61QsGl4mw116tJvlGr1Yo9GvWCX+xy
uhm4oJKI/qNXHwgpDu2o2VNwbV/9pVOw64MXYWRmAReHEgETb38Cq38PhRSHBtf2BdcWJuPx/uJQ
ul4dXk8tDt2nVtV2UFvYUXOpBffN4OJQegduLCX4UumicE0FQm+TXVL/Rd9UghhJzPs5vRcRQPo4
jlYn19ZTyxX1Xy8kDR8CD2JvoFl35nXd7i1Q26di98+V7cbaviNY27eERfjoyXO4HQy5eeX7vwAr
un4kwmkhPU/4/okzbkELfwF7A1a0H04d2ooqZBu6fdZOawu7ay/n9vUR8uC7cIsbq2tAoan6vUWM
0oduYLXnG2BCwVgYOi6FPx6NctnXciVtrNpyZdj4FDT+aqAOj+V5f9p1yFB8eEC11Kvq7BG4fLqE
3y0hbQyej21bxueytGmsOsvHZkxbji1jHsZ2LzPY4j9TXAQHN73GJeEkHeha6j3adxKjMnVqaTMs
Iw3u/udb4Y6nl2LLmCHc0kb2tYyhUW9JiYNzRy/Dh7/cwozSnzP0hoJ0FHXsdUXLoP4AA6ZNXHCL
mGXfnXMVreAgxD7oUYsYlBDgaxFDvj8BRbtqEROu53vbQm7LK9giprnjFjF9WdJHjGLYHtljlH29
fOkCzohm7RTJPGD7BHKTKBxR1AmsP5tBBgdyiPBU6p058zZsPjWef2/g2sLP2NAjRggPJPVbE8l4
g9r8oj9byuIzkvun17dNe9dQX8tQvs6kwIBuFHlt28GK7EpSmziDeQgWfyzl/d8c3sodQrRU7x/k
Kg6WNrLEtMGX9eMyBnWn0PCG0LPvyoWbH+l5Q2iSBpqghtDhQRMKm3IIl+0FA3sRHaWKSc8TI9p7
0Uh60++/gt3vX89G0kJIvKk7JovCVrEd2QfdtYq9Oj1/vVrJ+1vpBNqLxZpFR16z6K7LxeVAWi0Y
2xBrFx/h7eIVduF0bUYfpacdDsy09tyNj7gJI/pqHwwOPa8OAMJcDksfCUnJqbytQdulpuYK1FzB
jKTUszmQY1PGDPIpYwiwqpW0gb9p9PcGsxibNGqQTxoV3jKmtw27YtPG+aaNo/6+tExdNCE2bVxE
TxyJo3vouFQU4TZfZo5QSSr8mxZqCIFlLYH2tCbsJlJ1RpUSsYkjYXBPHUuxd0uKERbcn482wgJu
FcMt3ZEF6s7N5WOTR3/N2p5sglZkkq2v7oSdbx9G5I+dcxORNnVsMANEbHGov2WryaJDZoiHkk0y
lGx5A3P0c7AdPU07g0ji1qG+RpEWFO922Ict6L94eReePJrPMVm8PnCKHJs+fnDaBSLG+K3Y3fM2
uOeffgduuwX+9/G34Dc/+COcKbmAhpzMK23TPvqNjqFjM/EcOlcQxMiuDo7kYmkl0OoFO4AhQNIY
Z8ZRbYDSbScxN98I9z93Fx/39nPrEeFbxb/RMXQsd0QThEgtCQygsKTBbM323G2Sff2F1Xl9iNAU
9XPa1S4htE373JhCZXSwIHTQdzASv4tCNoDiFdT6p4jkcLX1vMQrw8NBCcDXglE5sq/fv8BTyEm+
JpJK34tYBrDbTLSn0pFmXwFFxL2n4oNo25rrGDXssDapol0JauYddDD9RsfQsXQOYwMidPCrNBea
ic1rcBq2xEhsgEBwLgJ5EAiU0D6tOAkU1fN5O+hzzJ1F8bfG6kp47+cPIhOoABGlF30FBpNopKn3
iPYi6oFK9Q9BgQgVdQomTawN1T5EUDcSA4+hY+mcyO0nJChEc6K9iEGBI5RRwmCHEsH+IIM8u6vq
9//Gx0ZwMymitUatGywlCbCX3hVTiUIkewTt3k1ROt7uSQXTIP8ORGuiOUZK9xFYah+CClsRJ07M
EPk+YRAusKPtKHD9FKI1Et/qEmGvWFKy4yySvViPUGhki4h3fhV/z2Ou9ReCtkWIBu4nGuvVuQ9L
jh8uqpR81dEbEGY0Fw0DrIj2RnYzRaqiQf1Hs4VveuUfQS0NU2cOhwgXgCz+kcYEKXO73BsCuQAk
+gdEeIPBKEE0aAFfk4mLWPpFazQQ3//eRGOiNdGcGWDNmjWaI0eKTqIfvNlkiiN96AWICmWIWUAz
rxAlpg/RlmhMtCaaE+3F6upqQZ03R/41gQpVtKkcJTwgR9W7Em2Jxl6P8iLtI9oLwY328qYt349h
kxl1tVWUEdFAbIkkFvAmpwzFFp7KgeJDWwv8NGcbAEWB6gfJnnXU98dgNHXZUTO2DD4EENGUaIvO
/7pgmvP/1q9f7yV9UFxctBFnA/3UYknEQJHkiaKwQKQHfjxEU6TtBqIx0ZpoHoIIWr9+MlMbK+mf
wN66rnjLEClyWyRHFw8QLYmmTof3yWBah0HCnpcXLlwoUXDA45UfN+LsWiaT2SvHVMGgXYh2REOi
JdH0+PGiSqIx0dp/TIihV1lZKZN4KNr26cGUtFHjzOb4aS7sHYPz62hiM20MQr1vMLoSk1K0Tpfj
9dLibeuIths3bvR21/I6AILJy1+6W6vVzaqrrXa53U5dpAMkI8nl02r1ruSUNB2Wje0pPrx1didt
1TtEBSvEKbRht9lv9rjd5ViIqKMLxjyDwTHyiVZEM6Id0dBn9XfU877z9Djpih07dngmT56VpNfH
7Za02on19bVoSNh1ohiTBANV5/vEPhPf6bTOLivbU++nZUfndBrsIXuATjxw4OvWIUOGvY6VNovj
4y1jMHWM13b5JhKN2QUDCOugmM1xXtL5JPZx5M8/cWJ3U1fE79G0F8EXyM1f8ppeZ3jIjn10W5qb
PDiPsCTEpMENF/nk55OrR9Y+GXwlh7c9HE67zpZuw71+z6CsrEypunLmw+TUURew8fOt5jiLVsbk
scfjJoyBGJMG19/Qo34RRpNZSUxKlRDi7kJL/VGy9v06P9zivyoJEHwshQ8pgpSVv3gMdtt9CSeW
XokMANaWZq8TmywjN2pAiE3OeE1FPfcbFr2U2ImLt2govEsRPgrykJ/vi/LJPQ3i9ZpSwWIlL2/x
ChCl51EizKBp5W02Kzgcdg/mmgWfVIjZCf3TDEIhJA+BOSifTyldyuq5PZ4DlL+h8G5PRT70z9RX
6xBHUCb448k5OUtWY/+cpzBOsJzgxjSNnBNhVjipFJqMHhQMMrWN9ldZxDii2wmRVOg2o3cRwEkY
PoJxEZKHwByUz6eUbmnp1g1+ca+Gd5+X+zpBaq+WcHGTnb04ExngTowXrUKOzcUXiOOZuhFj70Oh
qD32Y0mmzruciBou2lBXCXzoXSth+Ai6R0geAnOEq+U+TrLat4VET1pamhL8IGQnYOV1ITLBTHyL
HHy5Mbg7FXnFQlgDIcIrb3s96yEPCprCRGjGjRoq2iDcPkG3Cb1LOZrggUdgjt6K+46W/wcSz8ii
gim1BQAAAABJRU5ErkJggg==
HIVEIELD_ICON_PNG
}

# Linux only: install the app icon (when the release ships one) and write a
# .desktop menu entry so hiveField shows up in the application launcher. The
# entry lives in $XDG_DATA_HOME/applications (default
# $HOME/.local/share/applications) and the icon in the hicolor theme under
# the same data dir — the standard user-local locations, no root needed.
# Best-effort: a failure here must not undo a successful binary install.
# Must mirror updater.rs `register_desktop_entry()` — same paths, same entry.
install_desktop_entry() {
    bin_path="$1"
    stagedir="$2"

    if [ -z "${XDG_DATA_HOME:-}" ] && [ -z "${HOME:-}" ]; then
        return 1
    fi
    if [ -n "${XDG_DATA_HOME:-}" ]; then
        data_home="$XDG_DATA_HOME"
    else
        data_home="$HOME/.local/share"
    fi

    # Prefer the hivefield.png shipped in the release tarball; older releases
    # and bare-binary assets have none, so fall back to the icon bundled in
    # this script. Only if that also fails use a stock terminal icon.
    icon_src=""
    for candidate in "$stagedir/hivefield.png" "$stagedir/128x128.png"; do
        [ -f "$candidate" ] && icon_src="$candidate" && break
    done
    if [ -z "$icon_src" ]; then
        icon_src="$(find "$stagedir" -type f \( -name 'hivefield.png' -o -name '128x128.png' \) 2>/dev/null | head -n1)"
    fi
    icon_dir="$data_home/icons/hicolor/128x128/apps"
    # Name the icon for the application id (the freedesktop convention) and
    # keep the old hivefield.png name as an alias for existing launchers.
    icon_target="$icon_dir/$APP_ID.png"
    icon_legacy="$icon_dir/hivefield.png"
    if [ -n "$icon_src" ] && mkdir -p "$icon_dir" \
        && cp "$icon_src" "$icon_target" && cp "$icon_target" "$icon_legacy"; then
        icon_name="$APP_ID"
    elif mkdir -p "$icon_dir" && install_bundled_icon "$icon_target" \
        && cp "$icon_target" "$icon_legacy"; then
        icon_name="$APP_ID"
    else
        rm -f "$icon_target" "$icon_legacy" 2>/dev/null || true
        icon_name="utilities-terminal"
    fi
    if [ "$icon_name" = "$APP_ID" ]; then
        # Refresh icon caches when the tooling exists (best-effort) so the
        # launcher picks the icon up immediately.
        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
            gtk-update-icon-cache -f -t "$data_home/icons/hicolor" >/dev/null 2>&1 || true
        fi
    fi

    apps_dir="$data_home/applications"
    mkdir -p "$apps_dir" || return 1
    desktop_file="$apps_dir/$APP_ID.desktop"
    # Drop the pre-app-id entry name so upgrades don't leave a duplicate
    # launcher behind.
    rm -f "$apps_dir/hivefield.desktop" 2>/dev/null || true
    {
        printf '[Desktop Entry]\n'
        printf 'Type=Application\n'
        printf 'Version=1.0\n'
        printf 'Name=hiveField Terminal\n'
        printf 'GenericName=Terminal\n'
        printf 'Comment=A desktop terminal for coding-agent workflows\n'
        printf 'Exec="%s"\n' "$bin_path"
        printf 'Icon=%s\n' "$icon_name"
        printf 'Terminal=false\n'
        printf 'Categories=TerminalEmulator;System;Utility;\n'
        printf 'Keywords=terminal;shell;console;\n'
        printf 'StartupNotify=true\n'
        printf 'StartupWMClass=%s\n' "$APP_ID"
    } > "$desktop_file" || return 1
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$apps_dir" >/dev/null 2>&1 || true
    fi
    say "Registered a desktop menu entry ($desktop_file)"
}

# macOS only: create/refresh a minimal .app bundle in $HOME/Applications so
# hiveField shows up in Launchpad, Spotlight, and Finder's Applications. The
# bundle wraps a copy of the installed binary plus an Info.plist (the
# release tarball optionally ships the icon as hivefield.icns). It is
# rewritten on every install/update so it always runs the current binary.
# Best-effort: a failure here must not undo a successful binary install.
# Must mirror updater.rs `register_app_bundle()` — same paths, same plist.
install_app_bundle() {    bin_path="$1"
    stagedir="$2"
    version="${3#v}"

    [ -n "${HOME:-}" ] || return 1
    apps_dir="$HOME/Applications"
    app_dir="$apps_dir/hiveField Terminal.app"
    tmp_app="$apps_dir/hiveField Terminal.app.new.$$"

    mkdir -p "$apps_dir" || return 1
    rm -rf "$tmp_app"
    mkdir -p "$tmp_app/Contents/MacOS" "$tmp_app/Contents/Resources" || { rm -rf "$tmp_app"; return 1; }

    cp "$bin_path" "$tmp_app/Contents/MacOS/hivefield" || { rm -rf "$tmp_app"; return 1; }
    chmod +x "$tmp_app/Contents/MacOS/hivefield" 2>/dev/null || true

    # New releases ship hivefield.icns in the tarball; older releases have
    # none, in which case Launchpad shows a generic icon.
    icns=""
    for candidate in "$stagedir/hivefield.icns" "$stagedir/icon.icns"; do
        [ -f "$candidate" ] && icns="$candidate" && break
    done
    if [ -z "$icns" ]; then
        icns="$(find "$stagedir" -type f -name '*.icns' 2>/dev/null | head -n1)"
    fi
    if [ -n "$icns" ]; then
        cp "$icns" "$tmp_app/Contents/Resources/icon.icns" || true
    fi

    # Finder/About show the short version (drop the "-build.N" suffix);
    # CFBundleVersion carries the full tag so Launchpad can tell builds apart.
    short_version="${version%%-build.*}"
    cat > "$tmp_app/Contents/Info.plist" <<EOF || { rm -rf "$tmp_app"; return 1; }
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>hiveField</string>
  <key>CFBundleDisplayName</key>
  <string>hiveField Terminal</string>
  <key>CFBundleIdentifier</key>
  <string>dev.hivefield.terminal</string>
  <key>CFBundleExecutable</key>
  <string>hivefield</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>CFBundleShortVersionString</key>
  <string>$short_version</string>
  <key>LSMinimumSystemVersion</key>
  <string>10.13</string>
</dict>
</plist>
EOF

    # Swap the new bundle in (rename over a non-empty dir fails on unix, so
    # drop the old one first; Launchpad re-indexes ~/Applications).
    rm -rf "$app_dir" && mv "$tmp_app" "$app_dir" || { rm -rf "$tmp_app"; return 1; }
    say "Registered the app in Launchpad ($app_dir)"
}

# Resolve the demo project directory. Must mirror crates/hivefield-app/src/main.rs (--demo)
# `demo_dir()`: HF_DEMO_DIR when set, otherwise the app's data dir plus
# `dev.hivefield.terminal/demo`.
demo_project_dir() {
    if [ -n "${HF_DEMO_DIR:-}" ]; then
        printf '%s\n' "$HF_DEMO_DIR"
        return 0
    fi
    case "$os_key" in
        linux)
            if [ -n "${XDG_DATA_HOME:-}" ]; then
                printf '%s\n' "$XDG_DATA_HOME/dev.hivefield.terminal/demo"
            else
                [ -n "${HOME:-}" ] || return 1
                printf '%s\n' "$HOME/.local/share/dev.hivefield.terminal/demo"
            fi
            ;;
        macos)
            [ -n "${HOME:-}" ] || return 1
            printf '%s\n' "$HOME/Library/Application Support/dev.hivefield.terminal/demo"
            ;;
        *) return 1 ;;
    esac
}

# Linux only: write the "hiveField Demo" menu entry next to the normal one.
# It launches the installed binary with `--demo`, which opens the sample
# project directory.
install_demo_desktop_entry() {
    bin_path="$1"

    if [ -n "${XDG_DATA_HOME:-}" ]; then
        data_home="$XDG_DATA_HOME"
    elif [ -n "${HOME:-}" ]; then
        data_home="$HOME/.local/share"
    else
        return 1
    fi
    apps_dir="$data_home/applications"
    mkdir -p "$apps_dir" || return 1
    if [ -f "$data_home/icons/hicolor/128x128/apps/$APP_ID.png" ]; then
        icon_name="$APP_ID"
    elif [ -f "$data_home/icons/hicolor/128x128/apps/hivefield.png" ]; then
        icon_name="hivefield"
    else
        icon_name="utilities-terminal"
    fi
    desktop_file="$apps_dir/$APP_ID.demo.desktop"
    rm -f "$apps_dir/hivefield-demo.desktop" 2>/dev/null || true
    {
        printf '[Desktop Entry]\n'
        printf 'Type=Application\n'
        printf 'Version=1.0\n'
        printf 'Name=hiveField Demo\n'
        printf 'GenericName=Terminal Demo\n'
        printf 'Comment=Try hiveField in a throwaway sample project\n'
        printf 'Exec="%s" --demo\n' "$bin_path"
        printf 'Icon=%s\n' "$icon_name"
        printf 'Terminal=false\n'
        printf 'Categories=TerminalEmulator;System;Utility;\n'
        printf 'Keywords=terminal;demo;\n'
        printf 'StartupNotify=true\n'
        printf 'StartupWMClass=%s\n' "$APP_ID"
    } > "$desktop_file" || return 1
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$apps_dir" >/dev/null 2>&1 || true
    fi
    say "Registered the demo launcher ($desktop_file)"
}

# macOS only: a second app bundle ("hiveField Demo.app") whose wrapper script
# execs the installed binary with `--demo`.
install_demo_app_bundle() {
    bin_path="$1"
    stagedir="$2"
    version="${3#v}"

    [ -n "${HOME:-}" ] || return 1
    apps_dir="$HOME/Applications"
    app_dir="$apps_dir/hiveField Demo.app"
    tmp_app="$apps_dir/hiveField Demo.app.new.$$"

    mkdir -p "$apps_dir" || return 1
    rm -rf "$tmp_app"
    mkdir -p "$tmp_app/Contents/MacOS" "$tmp_app/Contents/Resources" || { rm -rf "$tmp_app"; return 1; }

    {
        printf '#!/bin/sh\n'
        printf 'exec "%s" --demo "$@"\n' "$bin_path"
    } > "$tmp_app/Contents/MacOS/hivefield-demo" || { rm -rf "$tmp_app"; return 1; }
    chmod +x "$tmp_app/Contents/MacOS/hivefield-demo" 2>/dev/null || true

    icns=""
    for candidate in "$stagedir/hivefield.icns" "$stagedir/icon.icns"; do
        [ -f "$candidate" ] && icns="$candidate" && break
    done
    if [ -z "$icns" ]; then
        icns="$(find "$stagedir" -type f -name '*.icns' 2>/dev/null | head -n1)"
    fi
    if [ -n "$icns" ]; then
        cp "$icns" "$tmp_app/Contents/Resources/icon.icns" || true
    fi

    short_version="${version%%-build.*}"
    cat > "$tmp_app/Contents/Info.plist" <<EOF || { rm -rf "$tmp_app"; return 1; }
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>hiveField Demo</string>
  <key>CFBundleDisplayName</key>
  <string>hiveField Demo</string>
  <key>CFBundleIdentifier</key>
  <string>dev.hivefield.terminal.demo</string>
  <key>CFBundleExecutable</key>
  <string>hivefield-demo</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>CFBundleShortVersionString</key>
  <string>$short_version</string>
  <key>LSMinimumSystemVersion</key>
  <string>10.13</string>
</dict>
</plist>
EOF

    rm -rf "$app_dir" && mv "$tmp_app" "$app_dir" || { rm -rf "$tmp_app"; return 1; }
    say "Registered the demo app in Launchpad ($app_dir)"
}

# Create the sample project folder and a launcher that opens it with `--demo`.
# The binary fills in the sample files on first launch; the README written here
# is the fallback when the demo has never been opened. Best-effort: a failure
# must not undo a successful install.
install_demo() {
    bin_path="$1"
    stagedir="$2"
    version="$3"

    [ "${HF_NO_DEMO:-0}" = "1" ] && return 0
    demo_dir="$(demo_project_dir)" || return 1
    mkdir -p "$demo_dir" || return 1
    if [ ! -f "$demo_dir/README.md" ]; then
        cat > "$demo_dir/README.md" <<'EOF' || return 1
# hiveField demo project

This throwaway project is created by the hiveField installer. Launch
"hiveField Demo" (or run `hivefield --demo`) to open the app in this
directory. Edit or delete it at any time; the next demo launch recreates it.
EOF
    fi

    case "$os_key" in
        linux) install_demo_desktop_entry "$bin_path" || return 1 ;;
        macos) install_demo_app_bundle "$bin_path" "$stagedir" "$version" || return 1 ;;
        *) return 1 ;;
    esac
    say "Demo project ready at $demo_dir"
}

# Map `uname` output to the OS/arch keys used in release asset names.
detect_platform() {
    os="$(uname -s 2>/dev/null || printf 'unknown')"
    mach="$(uname -m 2>/dev/null || printf 'unknown')"
    case "$os" in
        Linux) os_key="linux" ;;
        Darwin) os_key="macos" ;;
        MINGW*|MSYS*|CYGWIN*) os_key="windows" ;;
        *) die "unsupported OS: $os" ;;
    esac
    case "$mach" in
        x86_64|amd64) arch="x86_64" ;;
        aarch64|arm64) arch="aarch64" ;;
        *) die "unsupported architecture: $mach" ;;
    esac
}

# Resolve the release tag: HF_VERSION override, else the latest release.
resolve_version() {
    if [ -n "${HF_VERSION:-}" ]; then
        version="$HF_VERSION"
        case "$version" in v*) ;; *) version="v$version" ;; esac
        say "Installing hiveField $version"
        return
    fi
    say "Checking GitHub for the latest hiveField release…"
    json="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest")" \
        || die "failed to query GitHub releases for $REPO"
    version="$(printf '%s' "$json" \
        | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n1 \
        | cut -d'"' -f4)"
    [ -n "$version" ] || die "could not determine the latest release version"
    say "Latest release: $version"
}

# Print the SHA-256 digest of a file, using whichever standard tool the host
# provides. Runs on Linux (sha256sum) and macOS (shasum); openssl is a last
# resort. Fails when no hasher is available so verification can never be
# silently skipped.
sha256_file() {
    file="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$file" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$file" | cut -d' ' -f1
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$file" | sed -E 's/^.*= //'
    else
        return 1
    fi
}

# Verify a downloaded asset against the release's `checksums.txt`. The file is
# generated by .github/workflows/release.yml in `sha256sum` format
# (`<hex>  <name>`), one line per published asset. A missing checksums file,
# a missing entry for the asset, or a digest mismatch is fatal: installers
# must never run an unverified binary (see docs/INSTALL.md). Both the
# built-in updater (updater.rs `verify_checksum`) and install.ps1 implement
# the same contract.
verify_checksum() {
    asset_file="$1"
    asset_name="$2"
    checksums="$tmpdir/checksums.txt"

    say "Verifying SHA-256 checksum for $asset_name…"
    if ! curl -fsSL --max-time 60 \
        "https://github.com/$REPO/releases/download/$version/checksums.txt" \
        -o "$checksums" 2>/dev/null; then
        die "release $version does not publish checksums.txt; refusing to install an unverified binary"
    fi

    expected="$(awk -v name="$asset_name" '
        NF >= 2 {
            file = $2
            sub(/^\*/, "", file)
            if (file == name) {
                print tolower($1)
                exit
            }
        }
    ' "$checksums")"
    [ -n "$expected" ] || die "checksums.txt for release $version has no entry for $asset_name; refusing to install"

    actual="$(sha256_file "$asset_file" | tr 'A-Z' 'a-z')" \
        || die "no SHA-256 tool available (need sha256sum, shasum, or openssl); refusing to install"
    if [ "$actual" != "$expected" ]; then
        die "SHA-256 mismatch for $asset_name (expected $expected, got $actual); refusing to install"
    fi
    say "Checksum verified."
}

# Asset candidates for this platform, in order of preference. Must mirror the
# repo-root `install-assets.json` contract (updater.rs embeds that file) and
# updater.rs `asset_candidates()`: canonical tarball, bare platform binary,
# then the plain `hivefield` binary older releases publish. The names are
# asserted by scripts/install-assets.test.ts.
asset_candidates() {
    if [ "$os_key" = "windows" ]; then
        printf '%s\n' "hivefield-windows-$arch.exe"
        return
    fi
    printf '%s\n' "hivefield-$os_key-$arch.tar.gz"
    printf '%s\n' "hivefield-$os_key-$arch"
    printf '%s\n' "$BIN_NAME"
}

download_and_install() {
    INSTALL_DIR="$(install_dir)"

    tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/hivefield-install.XXXXXX")"
    trap 'rm -rf "$tmpdir"' EXIT INT TERM

    # Try each candidate until one downloads; a failed probe must not abort
    # the whole install (curl -f exits non-zero on 404 and writes nothing).
    asset=""
    for candidate in $(asset_candidates); do
        url="https://github.com/$REPO/releases/download/$version/$candidate"
        if curl -fsSL --max-time 120 "$url" -o "$tmpdir/$candidate" 2>/dev/null; then
            asset="$candidate"
            say "Downloading $candidate…"
            break
        fi
    done
    [ -n "$asset" ] || die "no downloadable asset for $os_key-$arch in release $version"

    # Verify the download against the release's published SHA-256 before it is
    # extracted or installed.
    verify_checksum "$tmpdir/$asset" "$asset"

    # Extract tarballs (the canonical linux/macos asset); a raw binary is
    # used as-is.
    case "$asset" in
        *.tar.gz|*.tgz)
            tar -xzf "$tmpdir/$asset" -C "$tmpdir" || die "failed to extract $asset"
            ;;
    esac

    # Locate the binary — a tarball may nest it in a directory.
    bin=""
    for candidate in "$tmpdir/$BIN_NAME" "$tmpdir/$BIN_NAME.exe"; do
        [ -f "$candidate" ] && bin="$candidate" && break
    done
    if [ -z "$bin" ]; then
        bin="$(find "$tmpdir" -type f \( -name "$BIN_NAME" -o -name "$BIN_NAME.exe" \) | head -n1)"
    fi
    [ -n "$bin" ] || die "release $version does not contain a '$BIN_NAME' binary"

    mkdir -p "$INSTALL_DIR" || die "failed to create $INSTALL_DIR"
    dest="$INSTALL_DIR/$BIN_NAME"
    [ "$os_key" = "windows" ] && dest="$INSTALL_DIR/$BIN_NAME.exe"
    cp "$bin" "$dest" || die "failed to install to $dest"
    chmod +x "$dest" 2>/dev/null || true

    # Linux: register a .desktop menu entry so the app shows up in the
    # application launcher (best-effort, see install_desktop_entry).
    if [ "$os_key" = "linux" ]; then
        install_desktop_entry "$dest" "$tmpdir" || \
            say "warning: could not register a desktop menu entry — hivefield is still installed and runnable"
    fi

    # macOS: register a Launchpad .app bundle (best-effort, see
    # install_app_bundle).
    if [ "$os_key" = "macos" ]; then
        install_app_bundle "$dest" "$tmpdir" "$version" || \
            say "warning: could not register the app in Launchpad — hivefield is still installed and runnable"
    fi

    # Linux/macOS: seed a throwaway demo project and register a launcher for
    # it (`hivefield --demo`). Best-effort, like the launchers above.
    case "$os_key" in
        linux|macos)
            install_demo "$dest" "$tmpdir" "$version" || \
                say "warning: could not set up the demo launcher — hivefield is still installed and runnable"
            ;;
    esac

    say ""
    say "Installed hiveField $version to $dest"
    case ":$PATH:" in
        *":$INSTALL_DIR:"*) ;;
        *)
            say "Note: $INSTALL_DIR is not on your PATH — add it with:"
            say "  export PATH=\"$INSTALL_DIR:\$PATH\""
            ;;
    esac
}

detect_platform
resolve_version
download_and_install
