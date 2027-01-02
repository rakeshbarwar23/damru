(()=>{
const $=s=>document.querySelector(s),$$=s=>[...document.querySelectorAll(s)],still=matchMedia('(prefers-reduced-motion:reduce)').matches;

/* ---- downloads: one choice, used by every button */
const F={arm:['Download for Mac','Damru-0.4.1.dmg','12.4 MB, macOS 11 or later','.mac'],intel:['Download for Intel Mac','Damru-0.4.1-intel.dmg','24.2 MB, macOS 11 or later','.mac'],win:['Download for Windows','Damru-0.4.1-windows.zip','10.7 MB, Windows 10 or later','.windows']};
const ua=navigator.userAgent,phone=/iPhone|iPad|Android/.test(ua)||navigator.maxTouchPoints>1&&/Mac/.test(ua);
let os='arm';
function choose(k){os=k;const f=F[k];$(`.seg input[value=${k}]`).checked=true;
 $$('[data-get]').forEach(b=>{b.href='downloads/'+f[1];b.setAttribute('download','')});
 $('#get').textContent=f[0];$('#fine').textContent='Version 0.4.1, '+f[2];$('.which').hidden=k=='win'}
$$('.seg input').forEach(i=>i.addEventListener('change',()=>choose(i.value)));
function after(k){const f=F[k];$('#again').href='downloads/'+f[1];$('#after-steps').replaceChildren($(f[3]+' .steps').cloneNode(true));$('#after').showModal()}
if(phone){ // nothing here runs on a phone: offer to pass the link on instead
 $('.pick').classList.add('phone');$('.bar .btn').textContent='Send link';const url='https://rakeshbarwar23.github.io/damru/';
 $('#get').textContent='Send the link to my computer';$('#fine').textContent='Damru runs on Mac and Windows computers.';
 $$('[data-get]').forEach(b=>{b.removeAttribute('download');b.href='#top';b.addEventListener('click',async e=>{e.preventDefault();
  try{if(navigator.share)await navigator.share({title:'Damru',url});else{await navigator.clipboard.writeText(url);$('#fine').textContent='Link copied. Paste it into a message to yourself.'}}catch(x){}})});
}else{
 choose(/Windows/.test(ua)?'win':'arm');
 if(/Mac/.test(ua))navigator.userAgentData?.getHighEntropyValues?.(['architecture']).then(x=>x.architecture=='x86'&&choose('intel')).catch(()=>{});
 $$('[data-get]').forEach(b=>b.addEventListener('click',()=>setTimeout(after,350,os)));
 $$('.files [data-os]').forEach(b=>b.addEventListener('click',()=>setTimeout(after,350,b.dataset.os)));
}
$('#after').addEventListener('click',e=>{if(e.target==e.currentTarget)e.currentTarget.close()});

/* ---- where you are on the page */
const links=$$('nav a[href^="#"]');
const spy=()=>{$('#bar').classList.toggle('off',scrollY>8);let now;links.forEach(a=>{if($(a.hash).getBoundingClientRect().top<innerHeight*.4)now=a});
 if(now&&now.hash=='#questions'&&$('.tale').getBoundingClientRect().top<innerHeight*.35)now=null;links.forEach(a=>a==now?a.setAttribute('aria-current','true'):a.removeAttribute('aria-current'))};
addEventListener('scroll',spy,{passive:true});spy();

/* ---- wide view: the window sits up as it scrolls in, then the picture goes wide */
const cin=$('.cinema'),cine=$('#cine');let forced=null,last=0;
const view=w=>{if(cin.classList.contains('wide')==w)return;cin.classList.toggle('wide',w);$$('[data-view]').forEach(b=>b.setAttribute('aria-pressed',(b.dataset.view=='w')==w))};
const roll=()=>{const r=cin.getBoundingClientRect(),vh=innerHeight,p=-r.top/(r.height-vh);
 if(!still){const t=Math.max(0,Math.min(1,r.top/(vh*.8)));cine.style.setProperty('--tip',(t*26).toFixed(2)+'deg');cine.style.setProperty('--grow',(1-t*.07).toFixed(4))}
 if(forced!==null&&Math.abs(scrollY-last)>vh*.35)forced=null;
 view(forced??p>.38)};
const pick=w=>{forced=w;last=scrollY;view(w)};
addEventListener('scroll',()=>requestAnimationFrame(roll),{passive:true});addEventListener('resize',roll);roll();
$$('[data-view]').forEach(b=>b.addEventListener('click',()=>pick(b.dataset.view=='w')));
addEventListener('keydown',e=>{if(e.key.toLowerCase()!='t'||e.metaKey||e.ctrlKey||e.altKey||$('#after').open)return;const r=cin.getBoundingClientRect();if(r.top<innerHeight*.5&&r.bottom>innerHeight*.5)pick(!cin.classList.contains('wide'))});

/* ---- swipe: the app's own gesture, with its own distance */
const pad=$('#pad'),arrow=$('.arrow'),FAR=110,names=['Searching','On a channel, with the film in the corner','Watching a film'];let at=2,sum=0,busy=false,rest,from=null;
const step2=d=>{const n=at+d;if(n<0||n>2)return;at=n;pad.dataset.at=n;$('#where').textContent=names[n];$('#bk').disabled=n==0;$('#fw').disabled=n==2};
const lean=x=>{const ok=x>0?at>0:at<2,t=ok?Math.min(1,Math.abs(x)/FAR):0;arrow.classList.toggle('r',x<0);arrow.classList.toggle('full',t>=1);arrow.style.opacity=t;arrow.style.transform=`translateX(${(x<0?-1:1)*(-60+84*(1-(1-t)**3))}px)`;if(!still)pad.style.transform=t?`translateX(${(x>0?1:-1)*t*14}px)`:''};
const off=()=>{sum=0;lean(0)};
pad.addEventListener('wheel',e=>{if(Math.abs(e.deltaX)<=Math.abs(e.deltaY))return;e.preventDefault();clearTimeout(rest);rest=setTimeout(()=>{busy=false;off()},170);if(busy)return;sum-=e.deltaX;lean(sum);if(Math.abs(sum)>=FAR){const d=sum>0?-1:1;busy=true;setTimeout(()=>{step2(d);off()},110)}},{passive:false});
pad.addEventListener('pointerdown',e=>{if(e.button)return;from=e.clientX;pad.setPointerCapture(e.pointerId);pad.classList.add('held')});
pad.addEventListener('pointermove',e=>{if(from!==null)lean(e.clientX-from)});
const drop=e=>{if(from===null)return;const x=e.clientX-from;from=null;pad.classList.remove('held');if(e.type=='pointerup'&&Math.abs(x)>=FAR*.7)step2(x>0?-1:1);off()};
pad.addEventListener('pointerup',drop);pad.addEventListener('pointercancel',drop);
pad.addEventListener('keydown',e=>{const d={ArrowLeft:-1,ArrowRight:1}[e.key];if(d){e.preventDefault();step2(d)}});
$('#bk').addEventListener('click',()=>step2(-1));$('#fw').addEventListener('click',()=>step2(1));

/* ---- keyboard */
const K={Space:'play or pause',K:'play or pause',J:'back 10 seconds',L:'forward 10 seconds',C:'subtitles on or off',S:'slide the sidebar in or out',Z:'fill the screen',R:'loop this video',T:'wide picture',I:'send the video to the corner',M:'mute',F:'full screen',N:'show or hide the video','<':'slower','>':'faster','−':'a tenth slower','+':'a tenth faster','/':'search'};
for(let i=0;i<10;i++)K[i]=i?`jump to ${i}0% of the video`:'back to the start';
const board=$('#board'),told=$('#told'),by={};
const show=c=>{told.innerHTML='<b></b> ';told.firstChild.textContent=c;told.append(K[c]);board.querySelector('.on')?.classList.remove('on');by[c].classList.add('on')};
[...['1234567890−+','QWERTYUIOP','ASDFGHJKL','ZXCVBNM<>/'].map(r=>[...r]),['Space']].forEach(r=>{const d=document.createElement('div');d.className='row';r.forEach(c=>{const on=K[c],e=document.createElement(on?'button':'span');e.className='k'+(c=='Space'?' space':'');e.textContent=c;if(on){e.type='button';e.setAttribute('aria-label',`${c}: ${on}`);e.addEventListener('pointerenter',()=>show(c));e.addEventListener('click',()=>show(c));e.addEventListener('focus',()=>show(c));by[c]=e}else e.setAttribute('aria-hidden','true');d.append(e)});board.append(d)});
let near=false;new IntersectionObserver(e=>near=e[0].isIntersecting,{threshold:.5}).observe(board);
addEventListener('keydown',e=>{if(!near||e.metaKey||e.ctrlKey||e.altKey||e.key==' '||$('#after').open)return;let k=e.key.toUpperCase();k={'-':'−','_':'−','=':'+',',':'<','.':'>'}[k]||k;if(by[k])show(k)});

/* ---- icon colours, remembered for the next visit */
const root=document.documentElement,paint=v=>{root.dataset.drum=v;$('meta[name=theme-color]').content=getComputedStyle(root).getPropertyValue('--ground').trim()};
let kept;try{kept=localStorage.getItem('drum')}catch(e){}
$$('.icons input').forEach(i=>{if(i.value==kept){i.checked=true;paint(kept)}i.addEventListener('change',()=>{paint(i.value);try{localStorage.setItem('drum',i.value)}catch(e){}})});

/* ---- the drum: two beads swing round the knot and strike either side */
const L=$$('.l'),cords=[...$('#cords').children],beads=[...$('#beads').children],MAX=60,R=192,Y=170;let a=MAX,v=0,goal=1,kick=[0,0],t0=0,run=false,beats=[],ac;
function draw(){const r=a*Math.PI/180,c=(a-Math.max(-60,Math.min(60,v*.035)))*Math.PI/180*.35;
 [1,-1].forEach((s,i)=>{const x=800+s*R*Math.sin(r),y=Y-s*R*Math.cos(r);cords[i].setAttribute('d',`M800 ${Y-s*50}Q${(800+s*128*Math.sin(c)).toFixed(1)} ${(Y-s*128*Math.cos(c)).toFixed(1)} ${x.toFixed(1)} ${y.toFixed(1)}`);beads[i].setAttribute('cx',x.toFixed(1));beads[i].setAttribute('cy',y.toFixed(1))});
 const n=performance.now();L.forEach((g,i)=>{const s=i<2?0:i>2?1:2;let k=0;if(s<2&&!still&&kick[s]){const d=(n-kick[s])/1000;if(d<.5)k=Math.exp(-d*9)*Math.cos(d*70)*.055*(i%4?.7:1)}g.style.transform=k?`scaleY(${1-k})`:''})}
function step(n){const dt=Math.min(.02,(n-t0)/1000||.016);t0=n;while(beats.length&&beats[0]<=n){beats.shift();goal=-goal}
 v+=(goal*90-a)*900*dt;v*=Math.exp(-6*dt);a+=v*dt;if(Math.abs(a)>MAX){const s=Math.sign(a);if(Math.abs(v)>260){const d=s>0?1:0;kick[d]=performance.now();if(ac)sound(d)}a=s*MAX;v*=-.12}
 draw();if(beats.length||Math.abs(v)>12||n-Math.max(...kick)<600)requestAnimationFrame(step);else{run=false;a=goal*MAX;v=0;draw()}}
function play(p){let t=performance.now();beats=p.map(d=>t+=d);if(!run){run=true;t0=performance.now();requestAnimationFrame(step)}}
function sound(side){const t=ac.currentTime,o=ac.createOscillator(),g=ac.createGain(),f=side?232:198;o.frequency.setValueAtTime(f*2.1,t);o.frequency.exponentialRampToValueAtTime(f,t+.045);o.frequency.exponentialRampToValueAtTime(f*.86,t+.26);g.gain.setValueAtTime(.0001,t);g.gain.exponentialRampToValueAtTime(.45,t+.004);g.gain.exponentialRampToValueAtTime(.0001,t+.3);o.connect(g).connect(ac.destination);o.start(t);o.stop(t+.32);
 const len=ac.sampleRate*.03|0,b=ac.createBuffer(1,len,ac.sampleRate),d=b.getChannelData(0);for(let i=0;i<len;i++)d[i]=(Math.random()*2-1)*(1-i/len)**3;const s=ac.createBufferSource(),h=ac.createBiquadFilter(),q=ac.createGain();s.buffer=b;h.type='bandpass';h.frequency.value=1900;q.gain.value=.4;s.connect(h).connect(q).connect(ac.destination);s.start(t)}
$('.drum').addEventListener('click',()=>{const A=window.AudioContext||window.webkitAudioContext;if(!ac&&A)ac=new A();ac&&ac.resume();play([0,170,170,110,110,110,190,120,120])});
draw();if(!still)setTimeout(()=>play([0,190,190]),700);
})();
