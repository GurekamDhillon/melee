fx 1
# Prism+: 6 glowing crystal shards radiating around a sharp hollow ring inside a crisp hex boundary.
hex 0.72
edge width:0.012:0.032
fill back 0.7 0.7
ring 0.42 width:0.02:0.065
fill back 0.2 0.85
glow back 1.1 glow:0.35:1.0
# Outer radiating shards
spin 0.04
repeat 6
offset 0.64 0
scale 0.42 0.14
hex 0.6
fill front 1.0 0.9
edge 0.03
fill front 1.5 0.95
# Secondary offset micro-sparks
reset_uv
spin -0.04
rotate 0.5235988
repeat 6
offset 0.78 0
disk 0.075
fill front 1.8 1
