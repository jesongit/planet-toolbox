// Original 2560×1440 PNGs, identical masks on both record banners. Crop y=399..430,
// x=2047..2161 and 2186..2322, resize luma to 96×24 bilinearly and pack >=197 MSB first.
function unpack(encoded: string) {
  const bytes = atob(encoded)
  return Float32Array.from({ length: bytes.length * 8 }, (_, i) => (bytes.charCodeAt(i >> 3) >> (7 - (i & 7))) & 1)
}

export const recordTitle = unpack('//+H/8f///8AAH//AD+H/4OAAfAAAD//ABAAH4eAAfAAAD/gAAAAHweAAfl/+D/gACAAHg+AAf//+D/g4eAAHhh/wfgAAD/g4+GGHBB/wfgAAD/gw+GGOAD/wfwf+D/gwGGHuAD/wf//+D/ggCAAfAGAAcAAAAfgACAAP4OAAcAAAAfgACAAPweAAcAAAA/gBiAAPgeAA/h4PD/gBiG8PACH//A4GD/ghiAYfACH//g4AD/ghiAAfACH//xAAH/xxiEA/A+H8P8AAf//xiEA//+H8PwAAf//wAOA//iH8PAIAH/gwAMAeACD4OA4YA/gwAAAGACAAOAAcA/gwAAIGADAAeGAfA/g/4Q8OD/gAfeAfx///+b/P//////Af///')
export const starTitle = unpack('/wAP8///4f/H//8PwAAP8YAH4cAD/gMPwAAP4YAH4cADwAMPwP+P44AH4cfjwAMPw/wPw8GHgEAD4B8PwAAPxmOHgEAD/D8PwAAPgCOPgEPD/j8Pw/+PgGMHwMAD/j8PwAAPgOEB4cAD/j8PwAAPgOEB4cAD/B4B4AP/4cED4P//gAAA4Yf/4cDj4AABgAAAwAAHwMDjgAABgAAAwAADgEDDgIABwB4PgAAHgEAHgc4//D8Ph4f/gMQH4cYf/D8PgAAP/4YP4YYB/D8PwAAH/4YP4YYD+H8PwAAHgAwH4YY/+H8P/4f/gAgD4QA/8H8P/4P/gAABgAAB4P8PAAADjgDhgBABwf8PAAAD/zHzwDwBwf8PAAAD//f/w3//4/8f')
