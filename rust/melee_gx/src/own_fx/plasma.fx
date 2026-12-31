fx 1
# Plasma+: pulsing rail beam with electric side waves and glowing core.
beam width:0.14:0.32
fill front 2 1
glow back 1.4 glow:0.5:1.5
# Twin electric outer wave ribbons
warp trail:2.5:7.0 age:0.03:0.12
beam width:0.28:0.55
edge width:0.015:0.045
fill front 0.7 0.95
# Trailing pulse halo
reset_uv
scroll age:0:0.4 0
beam 0.78
glow back 0.45 glow:0.25:0.85
fill back 0.25 0.35
