fx 1
# Vortex+: 8-blade turbine spiral with tight eye ring and orbiting sparks.
ring age:0.18:0.32 width:0.022:0.06
fill front 2 1
glow back 1.2 glow:0.4:1.2
# Sweeping 8-blade turbine behind fighter
spin -0.09
repeat 8
offset 0.48 0
scale 0.55 0.14
disk 0.5
fill back 1.0 0.9
# Outer orbiting spark nodes
reset_uv
spin 0.065
rotate 0.392699
repeat 8
offset 0.72 0
disk 0.065
fill front 1.8 1
