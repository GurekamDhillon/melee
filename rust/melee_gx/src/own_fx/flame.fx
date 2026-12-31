fx 1
# Flame+: soaring phoenix crest with twin swept wing blades and ember halo.
scale 0.85 1.3
offset 0 -0.1
hex 0.42
fill front 1.8 1
glow back 1.1 glow:0.5:1.4
# Left and right swept wing blades (body behind fighter, hot leading edge in front)
reset_uv
repeat 2
offset 0.46 0.08
rotate 0.45
scale 0.5 1.35
hex 0.36
fill back 1.0 0.9
edge 0.028
fill front 1.8 0.95
# Outer ember ring
reset_uv
ring age:0.25:0.55 width:0.02:0.055
fill back 0.65 0.65
