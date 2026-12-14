// Original 2560×1440 PNGs, identical masks on both record banners. Crop y=399..430,
// x=2047..2161 and 2186..2322, resize luma to 96×24 bilinearly and pack >=197 MSB first.
function unpack(encoded: string) {
  const bytes = atob(encoded)
  return Float32Array.from({ length: bytes.length * 8 }, (_, i) => (bytes.charCodeAt(i >> 3) >> (7 - (i & 7))) & 1)
}

export const recordTitle = unpack('//+H/8f///8AAH//AD+H/4OAAfAAAD//ABAAH4eAAfAAAD/gAAAAHweAAfl/+D/gACAAHg+AAf//+D/g4eAAHhh/wfgAAD/g4+GGHBB/wfgAAD/gw+GGOAD/wfwf+D/gwGGHuAD/wf//+D/ggCAAfAGAAcAAAAfgACAAP4OAAcAAAAfgACAAPweAAcAAAA/gBiAAPgeAA/h4PD/gBiG8PACH//A4GD/ghiAYfACH//g4AD/ghiAAfACH//xAAH/xxiEA/A+H8P8AAf//xiEA//+H8PwAAf//wAOA//iH8PAIAH/gwAMAeACD4OA4YA/gwAAAGACAAOAAcA/gwAAIGADAAeGAfA/g/4Q8OD/gAfeAfx///+b/P//////Af///')
export const starTitle = unpack('/wAP8///4f/H//8PwAAP8YAH4cAD/gMPwAAP4YAH4cADwAMPwP+P44AH4cfjwAMPw/wPw8GHgEAD4B8PwAAPxmOHgEAD/D8PwAAPgCOPgEPD/j8Pw/+PgGMHwMAD/j8PwAAPgOEB4cAD/j8PwAAPgOEB4cAD/B4B4AP/4cED4P//gAAA4Yf/4cDj4AABgAAAwAAHwMDjgAABgAAAwAADgEDDgIABwB4PgAAHgEAHgc4//D8Ph4f/gMQH4cYf/D8PgAAP/4YP4YYB/D8PwAAH/4YP4YYD+H8PwAAHgAwH4YY/+H8P/4f/gAgD4QA/8H8P/4P/gAABgAAB4P8PAAADjgDhgBABwf8PAAAD/zHzwDwBwf8PAAAD//f/w3//4/8f')

// Lossless 3840×2160 popup normalized to 2560×1440. Binary luma masks only.
// 焕彩个体 at (2047,394), 137×33, threshold 197. MAX at y=490, h=30, threshold 165.
export const radiantTitle = unpack('4/P//////8P/+Px/4+H/gAfn/8H/+Pw/4+APgAeD/4H/8Pw/48APgAcH/wD/8PgBg4APgG4P/gB/8AAAAAcPiOAf/Bg/4QAAAAYPiEA/8DwP4QAAAAAHhAB34HwHwcAHAAAHxAXjgP8BwcAHAQAHzA+DgeeBwcAHAQhH+H8Hg8PBgcAHA5jHgAYPx8PjgcADwwhDgAAf/8P/gYQDwgADgAA//8P/wYQhwAABwBzz/8P/4QwhwAABwB/h/8P/4AwwwCAfwA/B/8P/4AAAwHA/wAeD/8P/4AAAgOAfgAYH/8P/4AABhAAHjEAP/8P/4eAHDgMDjHAf/8P/4fw/jw+D3Hg//8P/4fw/3x/j/Hj//8P/8fx//////H///+f/8/5/')
export const radiantLetters = [
  unpack('gAAAAAAAB8DwB8H4B8H4B+H4D+H4D+P4D+P8D/P8D/P8D/f8D3/8H3+8Hn88Hj8+Hj8eHj8eHj4ePh4ePAAfPAAeAAAAAAAA'),
  unpack('AAAAAAAAAHwAAP4AAP8AAf8AAf8AAf+AA/+AA//AB//AB+fAB+fgD+/gD//wD//wH//4H//4P4H4PwD8fgD8fgB8AAAAAAAA'),
  unpack('AAAAAAAAfgPwfwfwP4fgH4/AH//AD/+AB/8AA/4AA/4AAfwAAf4AA/4AB/8AB/+AD/+AH//AP4/gPwfwfwfw/gP4AAAAAAAA'),
]
