fx 1
# Lattice: counter-rotating interlocking hex reticle with crisp corner ticks.
hex 0.72
edge width:0.018:0.055
fill front 1 1
glow back 0 glow:0.25:0.9
# Inner counter-rotating hex mesh
spin -0.065
rotate 0.5235988
hex 0.54
edge width:0.014:0.042
fill back 0.45 0.95
rotate age:0:1.6
hex 0.34
edge 0.016
fill back 1.0 0.85
# Outer corner ticks
reset_uv
rotate 0.5235988
repeat 6
offset 0.76 0
scale 0.24 0.1
disk 0.55
fill front 2 1
