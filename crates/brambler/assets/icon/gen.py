import math, sys
# --- the bramble prompt: a thorny vine bent into ">", a glowing cursor, berries, tendrils --------------------
W=1024
def lerp(a,b,t): return a+(b-a)*t
# chevron spine (two straight arms with a tight bend)
P0=(350,322); P1=(650,520); P2=(350,718)
def spine(n=140):
    pts=[]
    for i in range(n+1):
        t=i/n
        if t<0.5: u=t/0.5; pts.append((lerp(P0[0],P1[0],u),lerp(P0[1],P1[1],u)))
        else: u=(t-0.5)/0.5; pts.append((lerp(P1[0],P2[0],u),lerp(P1[1],P2[1],u)))
    return pts
def normals(pts):
    out=[]
    for i,p in enumerate(pts):
        a=pts[max(i-1,0)]; b=pts[min(i+1,len(pts)-1)]
        dx,dy=b[0]-a[0],b[1]-a[1]; l=math.hypot(dx,dy) or 1
        out.append((-dy/l,dx/l))
    return out
pts=spine(); nrm=normals(pts)
def strand(phase,amp=24,freq=5.0):
    return [(x+nx*amp*math.sin(freq*math.pi*i/len(pts)*2+phase), y+ny*amp*math.sin(freq*math.pi*i/len(pts)*2+phase)) for i,((x,y),(nx,ny)) in enumerate(zip(pts,nrm))]
def d(points): return "M"+" L".join(f"{x:.1f} {y:.1f}" for x,y in points)
A=strand(0); B=strand(math.pi)
# thorns: sharp triangles on the outside of the bend, leaning along the vine
thorns=[]
n=len(pts)
for k in range(10,n-6,14):
    x,y=pts[k]; nx,ny=nrm[k]
    side=1 if (k//14)%2==0 else -1
    tx,ty=(pts[k+1][0]-pts[k-1][0],pts[k+1][1]-pts[k-1][1]); tl=math.hypot(tx,ty); tx/=tl; ty/=tl
    bx,by=x+nx*side*24,y+ny*side*24
    tip=(x+nx*side*(78)+tx*26, y+ny*side*(78)+ty*26)
    w=17
    thorns.append(f'<path d="M{bx-tx*w:.1f} {by-ty*w:.1f} L{tip[0]:.1f} {tip[1]:.1f} L{bx+tx*w:.1f} {by+ty*w:.1f} Z"/>')
thorn_svg="\n".join(thorns)
# berries at the open end of the vine (top left) and a second small cluster at the bottom
def berry(cx,cy,r,i=0):
    return f'''<g>
  <circle cx="{cx}" cy="{cy}" r="{r}" fill="url(#berry)"/>
  <circle cx="{cx-r*0.32:.1f}" cy="{cy-r*0.34:.1f}" r="{r*0.28:.1f}" fill="#fff" opacity=".55"/>
  <circle cx="{cx+r*0.18:.1f}" cy="{cy+r*0.2:.1f}" r="{r*0.5:.1f}" fill="#ff5fd2" opacity=".18"/>
</g>'''
berries="".join([berry(312,318,50),berry(240,380,42),berry(344,404,38),berry(292,240,34),berry(220,306,30)])
berries2="".join([berry(266,752,34),berry(214,704,28),berry(312,790,24)])
svg=f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
<defs>
  <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#101820"/><stop offset=".55" stop-color="#0a0f16"/><stop offset="1" stop-color="#05080c"/></linearGradient>
  <radialGradient id="aura" cx=".42" cy=".5" r=".62"><stop offset="0" stop-color="#2cff7a" stop-opacity=".34"/><stop offset=".5" stop-color="#17a85a" stop-opacity=".10"/><stop offset="1" stop-color="#17a85a" stop-opacity="0"/></radialGradient>
  <radialGradient id="aura2" cx=".78" cy=".2" r=".5"><stop offset="0" stop-color="#b266ff" stop-opacity=".30"/><stop offset="1" stop-color="#b266ff" stop-opacity="0"/></radialGradient>
  <linearGradient id="vineA" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#b9ffcf"/><stop offset=".5" stop-color="#3dff86"/><stop offset="1" stop-color="#12b85a"/></linearGradient>
  <linearGradient id="vineB" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="#0c7a3c"/><stop offset=".6" stop-color="#1fd96c"/><stop offset="1" stop-color="#7dffb0"/></linearGradient>
  <radialGradient id="berry" cx=".35" cy=".3" r=".9"><stop offset="0" stop-color="#e6b8ff"/><stop offset=".45" stop-color="#a855ff"/><stop offset="1" stop-color="#4b14a8"/></radialGradient>
  <linearGradient id="cursor" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#d8ffe6"/><stop offset=".4" stop-color="#4dff94"/><stop offset="1" stop-color="#18c262"/></linearGradient>
  <linearGradient id="rim" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#6cffa8" stop-opacity=".9"/><stop offset=".35" stop-color="#6cffa8" stop-opacity=".05"/><stop offset=".7" stop-color="#b266ff" stop-opacity=".05"/><stop offset="1" stop-color="#b266ff" stop-opacity=".8"/></linearGradient>
  <filter id="glow" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="22"/></filter>
  <filter id="glow2" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="8"/></filter>
  <pattern id="scan" width="8" height="8" patternUnits="userSpaceOnUse"><rect width="8" height="2" fill="#fff" opacity=".035"/></pattern>
  <clipPath id="sq"><rect x="100" y="100" width="824" height="824" rx="190"/></clipPath>
</defs>
<g filter="none">
<rect x="100" y="100" width="824" height="824" rx="190" fill="url(#bg)"/>
<g clip-path="url(#sq)">
  <rect x="100" y="100" width="824" height="824" fill="url(#aura)"/>
  <rect x="100" y="100" width="824" height="824" fill="url(#aura2)"/>
  
  <!-- faint circuit traces -->
  <g fill="none" stroke="#2cff7a" stroke-opacity=".06" stroke-width="3">
    <path d="M120 820 H330 L370 860 H560"/><path d="M904 300 H760 L720 260 H600"/><path d="M700 900 V820 L740 780 H904"/><path d="M120 200 H250 L290 160"/>
  </g>
  <g fill="#2cff7a" fill-opacity=".22"><circle cx="560" cy="860" r="7"/><circle cx="600" cy="260" r="7"/><circle cx="904" cy="780" r="7"/><circle cx="290" cy="160" r="7"/></g>
  <!-- glow under everything -->
  <g filter="url(#glow)" opacity=".95">
    <path d="{d(A)}" fill="none" stroke="#2cff7a" stroke-width="44" stroke-linecap="round" stroke-linejoin="round"/>
    <rect x="690" y="670" width="190" height="80" rx="16" fill="#2cff7a"/>
    <circle cx="290" cy="320" r="96" fill="#b266ff"/>
  </g>
  <!-- tendrils -->
  <g fill="none" stroke="#3dff86" stroke-width="13" stroke-linecap="round" opacity=".95">
    <path d="M650 520 C 730 470 780 470 806 424 C 826 388 800 360 772 374 C 752 384 758 410 778 408"/>
    <path d="M440 428 C 470 372 520 352 548 318 C 568 292 556 262 530 268"/>
    <path d="M472 610 C 500 668 548 690 574 724 C 592 748 574 778 548 770"/>
  </g>
  <!-- the vine: two strands twisted around each other -->
  <path d="{d(B)}" fill="none" stroke="#06361c" stroke-width="40" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="{d(B)}" fill="none" stroke="url(#vineB)" stroke-width="30" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="{d(A)}" fill="none" stroke="#06361c" stroke-width="46" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="{d(A)}" fill="none" stroke="url(#vineA)" stroke-width="34" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="{d(A)}" fill="none" stroke="#fff" stroke-opacity=".35" stroke-width="5" stroke-linecap="round" stroke-linejoin="round" transform="translate(-5,-6)"/>
  <!-- thorns -->
  <g fill="#e9fff1" stroke="#0a5a2c" stroke-width="3" stroke-linejoin="round">
{thorn_svg}
  </g>
  <!-- berries -->
  {berries}
  <!-- cursor -->
  <rect x="690" y="670" width="190" height="80" rx="20" fill="url(#cursor)"/>
  <rect x="702" y="680" width="166" height="16" rx="8" fill="#fff" opacity=".45"/>
  <!-- sparkles -->
  <g fill="#fff" opacity=".9">
    <path d="M770 250 l7 22 22 7 -22 7 -7 22 -7 -22 -22 -7 22 -7z"/>
    <path d="M830 560 l5 15 15 5 -15 5 -5 15 -5 -15 -15 -5 15 -5z" opacity=".7"/>
    <path d="M420 860 l4 12 12 4 -12 4 -4 12 -4 -12 -12 -4 12 -4z" opacity=".6"/>
  </g>
</g>
<rect x="104" y="104" width="816" height="816" rx="186" fill="none" stroke="url(#rim)" stroke-width="5"/>
</g>
</svg>'''
open(sys.argv[1] if len(sys.argv)>1 else 'bramble.svg','w').write(svg)

# ---- variants -----------------------------------------------------------------------------------------------
import re
base=open(sys.argv[1] if len(sys.argv)>1 else 'bramble.svg').read()
# full-bleed square (connector icon, favicon, store art): the plate fills the canvas, no rim
full=base.replace('x="100" y="100" width="824" height="824" rx="190"','x="0" y="0" width="1024" height="1024" rx="0"')
full=full.replace('<rect x="100" y="100" width="824" height="824" fill="url(#aura)"/>','<rect width="1024" height="1024" fill="url(#aura)"/>').replace('<rect x="100" y="100" width="824" height="824" fill="url(#aura2)"/>','<rect width="1024" height="1024" fill="url(#aura2)"/>')
full=re.sub(r'<rect x="104" y="104"[^>]*/>','',full)
open('bramble-full.svg','w').write(full)
# adaptive-icon foreground: transparent, the art only, inside the 66 % safe zone
fg=re.sub(r'<rect x="100" y="100" width="824" height="824" rx="190" fill="url\(#bg\)"/>','',base)
fg=re.sub(r'<rect x="100" y="100"[^>]*fill="url\(#aura2?\)"/>','',fg)
fg=re.sub(r'<rect x="104" y="104"[^>]*/>','',fg)
fg=fg.replace('<g clip-path="url(#sq)">','<g transform="translate(512 512) scale(.96) translate(-512 -512)">')
fg=re.sub(r'<g fill="none" stroke="#2cff7a" stroke-opacity=".06".*?</g>\s*<g fill="#2cff7a" fill-opacity=".22">.*?</g>','',fg,flags=re.S)
open('bramble-fg.svg','w').write(fg)
