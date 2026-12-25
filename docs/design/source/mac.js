// Static design prototype. All signal levels, recordings and device names are examples.
const $=s=>document.querySelector(s), $$=s=>[...document.querySelectorAll(s)]
const repeat=(n,f)=>Array.from({length:n},(_,i)=>f(i)).join('')
const icon=(n,size=17)=>`<svg aria-hidden="true" class="icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linejoin="round" stroke-linecap="round">${icons[n]}</svg>`
const svg=(w,h,s)=>`<svg class="plot" viewBox="0 0 ${w} ${h}">${s}</svg>`
const btn=(text,fn='',cls='',title='')=>`<button class="${cls}" onclick="${fn}" title="${title}">${text}</button>`
const plain=(i,f,t)=>btn(icon(i,18),f,'plain',t)
const sw=(v,f,l)=>`<button role="switch" aria-label="${l}" aria-checked="${v}" class="switch" onclick="${f}"></button>`
const row=(l,r,cl='')=>`<div class="between ${cl}">${l}${r}</div>`
const field=(i,options,index,f,label)=>`<div class="field fill">${icon(i)}<select aria-label="${label}" onchange="${f}">${options.map((v,k)=>`<option ${index===k?'selected':''}>${v}</option>`).join('')}</select>${icon('chevrons-up-down',15).replace('class="icon"','class="icon right"')}</div>`
const escapeText=s=>s.replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;')
const light='<div class="lights"><i></i><i></i><i></i></div><div class="brand row"><div class="mark center">V</div> VoiceMe</div>'
const stamp=n=>[Math.floor(n/60),n%60].map(v=>String(v).padStart(2,'0')).join(':')
let page=location.hash.slice(1)||'recording',over=['voice-over','export'].includes(page),project=page==='new'?'Lake at dawn':over?'Across the lake':'Field notes'
let micOpen=page==='microphone',mic=0,monitor=true,processed=true,chain=true,preset=2,take=0,chosen=page==='equalizer'?4:page==='recording'?5:2,band=1
let devices=['Studio USB Mic','MacBook Pro Microphone','Audio Interface · Input 1'],presets=['Natural','Podcast','Narration','Deep & Warm']
const stages=[
 ['Input gain','volume-1',['Gain','dB',-24,24,1,3]],
 ['High-pass','chart-spline',['Cutoff','Hz',20,240,5,80],['Slope','dB/oct',6,24,6,12]],
 ['Noise suppression','audio-lines-off',['Amount','%',0,100,1,45]],
 ['Noise gate','fold-horizontal',['Threshold','dB',-80,0,1,-45],['Attack','ms',1,80,1,5],['Hold','ms',0,500,5,100],['Release','ms',10,900,5,180]],
 ['Equalizer','sliders-vertical',['Frequency','Hz',30,20000,1,140],['Gain','dB',-12,12,.5,2],['Q','',.2,5,.1,.8]],
 ['Compressor','gauge',['Threshold','dB',-36,0,1,-18],['Ratio',':1',1,10,.5,3],['Attack','ms',1,100,1,10],['Release','ms',10,500,5,120],['Makeup','dB',-12,12,.5,0]],
 ['De-esser','waves',['Frequency','Hz',3000,10000,100,6500],['Threshold','dB',-60,0,1,-24],['Range','dB',0,15,1,5]],
 ['Limiter','shield-check',['Ceiling','dB',-12,0,.1,-1],['Release','ms',10,500,5,100]]
]
const standard=stages.map(s=>s.slice(2).map(x=>x[5]))
const recipe=(gain,cut,amount,threshold,ratio,bands)=>({params:standard.map((p,i)=>i===0?[gain]:i===1?[cut,12]:i===2?[amount]:i===5?[threshold,ratio,10,120,0]:p.slice()),bands:bands.map((g,i)=>[[140,850,4200][i],g,[.8,1.1,.9][i]]),on:[true,true,true,false,true,true,false,true]})
let recipes=[recipe(0,65,25,-14,2,[1,-1,1]),recipe(2,90,55,-20,4,[2,-3,3]),recipe(3,80,45,-18,3,[2,-2,2.5]),recipe(2,60,30,-16,2.5,[4,-1,1])]
let state=structuredClone(recipes[preset])
const volumes=[page==='gain'?98:68,72,60]
function changePreset(i){preset=i;state=structuredClone(recipes[i]);chain=true;processed=true;render()}
function savePreset(){const name=prompt('Save voice preset as',presets[preset]+' copy')?.trim();if(name){presets.push(escapeText(name));recipes.push(structuredClone(state));changePreset(recipes.length-1)}}
const params=i=>i===4?state.bands[band]:state.params[i]
const unit=(x,u)=>(x>0&&u==='dB'?'+':'')+x+(u==='%'||u===':1'?'':' ')+u
const summary=i=>!state.on[i]?'Off':i===4?'3 bands':i===5?params(i)[1]+':1':unit(params(i)[0],stages[i][2][1])
function control(i,j){
 const [name,u,min,max,step]=stages[i][j+2],x=params(i)[j],args=`aria-label="${name} ${u}" min="${min}" max="${max}" step="${step}" value="${x}"`
 return `<label class="control"><span>${name}</span><input type="range" ${args} style="--v:${100*(x-min)/(max-min)}%" oninput="adjust(${i},${j},this)"><span class="value"><input type="number" ${args} onchange="adjust(${i},${j},this)">${u}</span></label>`
}
function adjust(i,j,input){
 let range=input.closest('label').querySelector('[type=range]')
 range.value=input.value||params(i)[j]
 params(i)[j]=Number(range.value)
 $('select[aria-label="Voice preset"]').selectedOptions[0].textContent=presets[preset]+' · Edited'
 if(i===5)updateGain()
 range.style.setProperty('--v',(range.value-range.min)/(range.max-range.min)*100+'%')
 input.closest('label').querySelector('[type=number]').value=range.value
 $('#s'+i).textContent=summary(i)
 if(i===0){state.on[0]=true;$('#s0').nextElementSibling.parentElement.nextElementSibling.setAttribute('aria-checked',true);$('#s0').textContent=summary(0);updateGain()}
 if(i===4||i===5)$('#curve').innerHTML=i===4?eqGraph():compressor()
}
function levels(){
 // Illustrative mic response, independent of the voice preset.
 const raw=volumes[mic]===0?-60:Math.min(0,Math.round((volumes[mic]-98)*.5)), input=raw+(state.on[0]&&chain?params(0)[0]:0)
 const [threshold,ratio,,,makeup]=params(5)
 const reduction=state.on[5]&&chain?Math.max(0,input-threshold)*(1-1/ratio):0
 const effect=input-reduction+(chain&&state.on[5]?makeup:0)
 const peak=processed&&chain?Math.min(effect,state.on[7]?params(7)[0]:0):raw
 return {raw,reduction,peak:volumes[mic]===0?-60:Math.round(peak)}
}
function compressor(){
 const [th,ratio,,,makeup]=params(5),k=(th+36)*3,y=x=>Math.max(0,Math.min(108,108-3*makeup-(x>k?k+(x-k)/ratio:x)))
 return svg(284,83,`<g transform="translate(3 3) scale(.70)"><path d="M0 0H108V108H0Z M0 36H108 M0 72H108M36 0V108 M72 0V108" fill="var(--plot)" stroke="var(--grid)"/><path stroke="#81818a" stroke-dasharray="4 4" d="M0 108L108 0"/><path fill="none" stroke="var(--accent)" stroke-width="3" d="M0 108${repeat(109,i=>'L'+i+' '+y(i))}"/><circle cx="${k}" cy="${y(k)}" r="5" fill="var(--accent)"/></g><g font-size="12" fill="var(--sub)"><text x="99" y="21">Gain reduction</text><text x="99" y="68">12</text><text x="175" y="68">6</text><text x="252" y="68">0 dB</text></g><rect x="99" y="34" width="173" height="10" rx="3" fill="#414752"/><rect x="${272-Math.min(12,levels().reduction)*173/12}" y="34" width="${Math.min(12,levels().reduction)*173/12}" height="10" rx="3" fill="var(--accent)"/>`)
}
function eqGraph(){
 const x=f=>284*Math.log10(f/20)/3,y=g=>55-4*g
 const response=t=>state.bands.reduce((a,[f,g,q])=>a+g*Math.exp(-.5*((t-x(f))*q/19)**2),0)
 return svg(284,132,`<rect width="284" height="110" rx="5" fill="var(--plot)"/><path stroke="var(--grid)" d="M0 55H284 M0 15H284 M0 95H284 ${[100,1000,10000].map(f=>'M'+x(f)+' 0v110').join(' ')}"/><path fill="#25425f" d="M0 110${repeat(142,i=>' L'+i*2+' '+(106-(22+11*Math.sin(i*.45)+9*Math.cos(i*1.75)+14*Math.cos(i*.89))*(1-Math.abs(60-i)/100)))}V110Z"/><path stroke="var(--accent)" stroke-width="2.3" fill="none" d="M0 55${repeat(285,i=>'L'+i+' '+y(response(i)))}"/>${state.bands.map(([f,g],i)=>`<circle data-band="${i}" cx="${x(f)}" cy="${y(response(x(f)))}" r="5.5" stroke="var(--accent)" stroke-width="2" fill="${i===band?'var(--accent)':'var(--plot)'}" style="cursor:grab"/>`).join('')}<g fill="var(--sub)" font-size="12"><text x="1" y="127">20</text><text x="55" y="127">100</text><text x="150" y="127">1k</text><text x="244" y="127">10k Hz</text></g>`)
}
document.addEventListener('pointerdown',e=>{
 if(!e.target.hasAttribute('data-band'))return
 const rect=e.target.ownerSVGElement.getBoundingClientRect()
 band=Number(e.target.dataset.band);render()
 document.onpointermove=v=>{
 const b=state.bands[band]
 b[0]=Math.min(20000,Math.max(30,Math.round(20*1000**((v.clientX-rect.left)/rect.width))))
 b[1]=Math.min(12,Math.max(-12,Math.round((55-(v.clientY-rect.top)*132/rect.height)/2)/2))
 render()}
 document.onpointerup=()=>{document.onpointermove=null;document.onpointerup=null}
})
function effects(){
 const dirty=JSON.stringify(state)!==JSON.stringify(recipes[preset])
 return `<aside>${row('<h2>Voice chain</h2>',sw(chain,'chain=!chain;render()','Voice chain'))}
 <div class="seg">${['Original','Processed'].map((t,i)=>btn(t,'processed='+!!i+';render()',processed===!!i?'selected':'')).join('')}</div>
 <div class="row">${field('sliders-horizontal',presets.map((v,i)=>v+(i===preset&&dirty?' · Edited':'')),preset,'changePreset(this.selectedIndex)','Voice preset')}${btn(icon('bookmark-plus',18),'savePreset()','','Save preset')}</div>
 <div class="chain">${stages.map(([title,ic,...spec],i)=>`<div class="stage ${i===chosen?'open':''}"><div class="stageTitle">${btn(icon(ic)+title+`<small id="s${i}">${summary(i)}</small>`+icon(i===chosen?'chevron-down':'chevron-right',14),'chosen=chosen==='+i+'?-1:'+i+';render()','plain')}${sw(state.on[i],'state.on['+i+']=!state.on['+i+'];render()',title)}</div>${chosen===i?`<div class="parameters">${i===5?'<div id="curve">'+compressor()+'</div>':i===4?'<div id="curve">'+eqGraph()+'</div><div class="seg">'+repeat(3,k=>btn('Band '+(k+1),'band='+k+';render()',k===band?'selected':''))+'</div>':''}${spec.map((_,j)=>control(i,j)).join('')}${i===2?'<small>Reduce steady sounds like fan noise.</small>':''}</div>`:''}</div>`).join('')}</div>
 <small class="row bottom">${icon('shield-check',16)} ${!processed?'Listening to the original':!chain?'All effects bypassed':'Original recording always kept'}</small></aside>`
}
function speech(w,h,seed=12,col='var(--wave)',count=390){
 const rand=()=> (seed=seed*16807%2147483647)/2147483647
 let a=0,d=0
 return svg(w,h,`<path fill="none" stroke="${col}" stroke-linecap="round" stroke-width="${w/count*.76}" d="${repeat(count,i=>{
 if(!d){a=rand()<.23?.018:.15+rand()*.82;d=Math.floor(rand()*11)+4}
 let v=Math.max(.45,h*.48*(.32+rand()*.68)*a*(.45+.55*Math.abs(Math.sin(d--*.47))))
 return 'M'+(i+.5)*w/count+' '+(h/2-v)+'v'+2*v
 })}"/>`)
}
const meter='<div class="meter"></div>'
let countdown=3,sampled=true
function inputRail(){
 const rec=page==='recording'&&!paused,ready=['microphone','gain'].includes(page)
 return `<aside><h2>Microphone</h2>
 ${btn(icon('mic')+devices[mic]+'<span class="right">'+icon('chevrons-up-down',15)+'</span>','micOpen=!micOpen;render()','full device')}
 ${micOpen?`<div class="menu">${devices.map((d,i)=>btn(icon(['mic','laptop','cable'][i])+d+(mic===i?'<span class="right">'+icon('check')+'</span>':''),'mic='+i+';micOpen=false;render()',mic===i?'chosen':'')).join('')}</div>`:''}
 <div>${row('<b>Input level</b>','<b class="num teal" id="peak">−12 dB</b>')}${meter}<small class="between"><span>Too quiet</span><span style="margin-left:18px">Good</span>Clip</small><div id="volume" style="margin-top:8px"><label class="control"><span>Mac input volume</span><input type="range" min="0" max="100" value="${volumes[mic]}" style="--v:${volumes[mic]}%" aria-label="Mac input volume" oninput="adjustVolume(this)"><span class="value"><input type="number" min="0" max="100" value="${volumes[mic]}" aria-label="Mac input volume percent" onchange="adjustVolume(this)">%</span></label></div></div>
 <div>${row('<span class="row">'+icon('headphones')+' Monitor</span>',sw(monitor,'monitor=!monitor;render()','Monitor'))}<small style="display:block;margin-top:5px">Wear headphones to avoid feedback.</small></div>
 ${row('<span class="row">'+icon('timer')+' Countdown</span>',`<select aria-label="Countdown" onchange="countdown=Number(this.value)">${[0,3,5,10].map(t=>'<option value="'+t+'" '+(t===countdown?'selected':'')+'>'+(t?t+' sec':'Off')+'</option>').join('')}</select>`)}
 <hr>
 ${row('<h3>Room noise</h3>','<small>'+(sampled?'−52 dB':'No sample')+'</small>')}
 <div class="stack">${sampled?'<small class="row teal">'+icon('circle-check',15)+' Narration suggested</small>':'<small>Stay quiet for five seconds.</small>'}${btn(icon('audio-lines')+(sampled?'Sample again':'Sample room noise'),'sampled=true;chosen=2;render()','full')}</div>
 <hr>${row('<h2>Takes</h2>','<small>'+(ready?0:over?1:3)+'</small>')}
 <div class="takes">${ready?'<small>Your recordings will appear here.</small>':repeat(over?1:3,i=>btn(row('<b>'+(over?'Take 01':'Take 0'+(3-i))+'</b>','<small class="row">'+(rec&&!i?'<span class="dot" style="color:var(--red)"></span>':'')+(over?'01:12':['00:42','00:39','00:16'][i])+'</small>')+speech(200,25,12+i,i===take?'var(--accent)':'#9296a2',over?120:390),'take='+i+';if(take)page=\'editor\';render()','take full '+(i===take?'active':'')))}</div>
 <div class="foot">${icon('audio-waveform',16)} 48 kHz &nbsp; · &nbsp; 24-bit &nbsp; · &nbsp; Mono</div></aside>`
}
const ruler=(n,t)=>`<div class="ruler" style="--step:${100/(n*5)}%">${repeat(n+1,i=>'<small style="left:'+i/n*100+'%">'+stamp(t*i)+'</small>')}</div>`
const head=p=>`<div class="playhead" style="left:${p}%"></div>`
const pill=(s,c='')=>`<div class="pill ${c}">${s}</div>`
const status=()=>`<div class="status between"><div class="row">${icon('headphones',15)} ${monitor?'Monitoring '+(processed&&chain?'processed':'original')+' audio':'Monitoring off'}</div><span class="row">${icon('circle-check',15)} Saved on this Mac</span></div>`
const zoom=plain('zoom-out','','Zoom out')+plain('zoom-in','','Zoom in')
const output=()=>`<div class="output">${row('<span class="row">'+icon('volume-2')+(processed&&chain?'Processed':'Original')+' level</span>','<b class="num teal">'+(processed&&chain?'−9':'−12')+' dB</b>')}${meter.replace('class="meter"','class="meter" style="--level:'+(processed&&chain?85:80)+'%"')}<div class="between">${['−60','−50','−40','−30','−20','−10','0 dB'].map(x=>'<small>'+x+'</small>').join('')}</div></div>`
const play=plain('skip-back','','Go to start')+plain('play','','Play')+plain('skip-forward','','Go to end')
let paused=false
function audioScreen(){
 const idle=['microphone','gain'].includes(page),editing=['editor','equalizer'].includes(page),duration=[42,39,16][take],total=editing?duration:50
 const clock=idle?'00:00':editing?stamp(Math.min(18,duration)):stamp(duration)
 const label=idle?pill(icon('mic',15)+'Ready'):editing?pill(icon('scissors',14)+'Editing'):paused?pill(icon('pause',14)+'Paused','paused'):pill('<i class="dot"></i>Recording','live')
 const tools=['Trim','Split','Delete','Fade'].map((s,i)=>btn(icon(['crop','scissors','trash-2','blend'][i])+s,'','plain')).join('')
 const track=idle?`<div class="center stack" style="height:246px;align-items:center"><div style="width:132px">${speech(132,47,98,'#90a7c0',49)}</div><b>Speak to check your level</b><small id="advice">Keep the meter in the green range.</small></div>`:`<div style="width:${duration/total*100}%">${speech(650,213,12+take)}</div>`
 return `<main><div class="row toolbar">${editing?tools:'<b>'+(idle?'New take':'Take 0'+(3-take))+'</b>'}<span class="right"></span>${zoom}</div>
 <div class="liveHead">${label}<time class="clock">${clock}<span>.0</span></time></div>
 <div class="graph">${editing?ruler(take===0?7:take===1?3:4,take===0?6:take===1?13:4):ruler(5,10)}
 <div class="waveArea center" style="${idle?'background:var(--plot);':''}height:246px;justify-content:start"><div class="gridlines" style="--step:${editing?100/[7,3,4][take]:20}%"></div>
 ${editing&&!take?'<div style="position:absolute;inset:0 auto 0 42.857%;width:14.286%;background:#389aff42;border-right:2px solid var(--accent)"></div>':''}${track}</div>${head(idle?0:editing?Math.min(100,1800/duration):duration/total*100)}</div>
 <div class="center transport">${idle?btn('<i class="dot"></i> Start recording',"go('recording')",'primary record'):editing?play+btn(icon('mic')+' New take',"go('microphone')"):btn(icon(paused?'mic':'pause')+(paused?'Continue recording':'Pause'),'paused=!paused;render()','primary')+btn(icon('square',15)+' Stop',"go('editor')")}</div>
 <small class="center">${idle?(countdown?countdown+'-second countdown':'No countdown'):editing&&!take?'Selected 00:18 – 00:24 &nbsp; · &nbsp; 6 seconds':editing?'Duration '+stamp(duration):'Take 0'+(3-take)+' &nbsp; · &nbsp; '+devices[mic]}</small>
 <div class="fill"></div>${output()}${status()}</main>`
}
function videoScreen(){
 const running=page==='narrating'
 return `<main><div class="preview"><div class="film">${plain('maximize','','Full screen')}</div></div>
 <div class="row" style="height:84px;padding:0 24px;gap:13px">${running?pill('<i class="dot"></i>Recording','live'):pill(icon('pause',14)+'Paused','paused')}<b class="num" style="font-size:18px">01:12.0 <small>/ 02:00.0</small></b><div class="center fill">${play}</div>${running?btn(icon('pause')+'Pause',"go('voice-over')",'primary'):btn(icon('mic')+'Continue recording from here',"go('narrating')",'primary')}${btn('Finish',"go('export')")}</div>
 <div class="toolbar row" style="border-top:1px solid var(--line);border-bottom:0"><h2>Timeline</h2><div class="fill"></div>${btn(icon('scan-line')+'Re-record section')}${zoom}</div>
 <div class="timeline"><div style="padding-top:40px"><div class="stack" style="height:67px;gap:4px"><b class="row">${icon('volume-2')}Video audio</b><select aria-label="Video audio"><option>Auto-duck</option><option>Keep</option><option>Mute</option></select></div><b class="row" style="height:60px">${icon('mic')}Narration</b></div>
 <div style="position:relative">${ruler(6,20)}
 <div class="lane" style="background:#2d2d34">${speech(630,49,17,'#b8bbce',320)}</div><div class="lane">${[22,19,19].map((p,i)=>'<div class="clip" style="width:'+p+'%">'+speech(6.3*p,47,i+44,'var(--wave)',p*3)+'</div>').join('')}<small class="center fill">No narration yet</small></div>${head(60)}</div></div>
 <small class="center" style="margin:17px 0">Video and narration ${running?'recording together':'paused together'}</small>${status()}</main>`
}
let fileName='',format=0,duck=true
function home(){
 return `<header>${light}</header><header style="grid-column:2/-1" class="center"><b>New project</b></header>
 <aside><h2>Recent projects</h2>${['Across the lake','Field notes','The water cycle','Morning walk'].map((name,i)=>btn(icon(i%2?'audio-lines':'clapperboard',21)+'<div class="stack" style="gap:3px;text-align:left"><b>'+name+'</b><small>'+['Today · 02:00','Today · 00:42','Yesterday · 04:18','Dec 21 · 03:06'][i]+'</small></div>',"openProject("+i+")",'plain recent')).join('')}<div class="bottom">${btn(icon('folder-open')+'Open project','','full')}</div></aside>
 <main class="center" style="grid-column:2/-1;background:var(--paper)"><div class="stack" style="width:532px;gap:22px">
 <h1>New project</h1><label class="stack"><b>Project name</b><input id="name" class="name" value="${escapeText(project)}" oninput="project=this.value"></label>
 <div class="stack"><b>Recording mode</b><div class="row">${['Voice Recording','Voice Over'].map((s,i)=>btn(icon(i?'clapperboard':'mic',21)+s,'over='+!!i+';render()','mode fill '+(over===!!i?'active':''))).join('')}</div></div>
 ${over?`<label class="drop center stack" ondragover="event.preventDefault()" ondrop="event.preventDefault();fileName=event.dataTransfer.files[0]?.name||'';render()">${icon('file-video',34)}<h3>${escapeText(fileName)||'Drop a video here'}</h3><span class="teal">Choose video…</span><input type="file" accept="video/*" hidden onchange="fileName=this.files[0].name;render()"></label>`:''}
 <div class="between"><small class="row">${icon('folder')} Movies / VoiceMe</small>${btn('Create project '+icon('arrow-right'),"go(over?'voice-over':'microphone')",'primary')}</div></div></main>`
}
function openProject(i){over=i%2===0;project=['Across the lake','Field notes','The water cycle','Morning walk'][i];go(over?'voice-over':'editor')}
function exportSheet(){
 return `<div class="veil center"><section class="sheet stack"><h2>Export ${escapeText(project)}</h2>
 ${over?'<div class="seg">'+['Finished video','Audio only'].map((s,i)=>btn(s,'format='+i+';render()',format===i?'selected':'')).join('')+'</div>':''}
 ${row('File name','<input class="name" value="'+escapeText(project)+'">')}
 ${row('Save to',field('folder',['Movies','Desktop','Documents'],0,'','Save to'))}
 ${row('Format',field('file-audio',over&&!format?['MP4 · 1920 × 1080']:['WAV','MP3','M4A'],0,'','Format'))}<hr>
 <b>Audio mix</b>
 ${(over?['Narration','Video audio']:['Voice']).map((t,i)=>'<label class="control"><span style="width:120px">'+t+'</span><input type="range" min="-30" max="6" value="'+(i?-6:0)+'" style="--v:'+(i?66.67:83.33)+'%" oninput="this.style.setProperty(\'--v\',(Number(this.value)+30)/36*100+\'%\');this.nextElementSibling.textContent=this.value+\' dB\'"><b style="width:68px;text-align:right">'+(i?'−6':'0')+' dB</b></label>').join('')}
 ${over?row('Lower video audio during narration',sw(duck,'duck=!duck;render()','Auto-duck')):''}
 ${row('Loudness target',field('volume-2',['−14 LUFS','−16 LUFS','−20 LUFS'],1,'','Loudness'))}
 <hr><div class="row"><small class="fill">${processed&&chain?'Processed':'Original'} · ${over?'02:00':'00:42'}</small>${btn('Cancel',"go(over?'voice-over':'editor')")}${btn('Export '+(over&&!format?'video':'audio'),'','primary')}</div></section></div>`
}
function go(s){if(s==='new')project='Untitled';page=s;micOpen=false;paused=false;take=0;render()}
function adjustVolume(input){
 const slider=$('#volume input[type=range]')
 slider.value=input.value || volumes[mic]
 volumes[mic]=Number(slider.value)
 slider.style.setProperty('--v',slider.value+'%')
 $('#volume input[type=number]').value=slider.value
 updateGain()
}
function updateGain(){
 const {raw:level,peak}=levels()
 if($('.output')){
 $('.output b').textContent=volumes[mic]?peak+' dB':'Muted'
 $('.output .meter').style.setProperty('--level',Math.min(100,100+peak/60*100)+'%')
 }
 if(chosen===5)$('#curve').innerHTML=compressor()
 if($('#advice')){
 $('#advice').textContent=level>=0?'Clipping. Lower Mac input volume.':level< -36?'Too quiet. Raise Mac input volume.':'Keep the meter in the green range.'
 $('#advice').style.color=level>=0?'var(--warning)':''
 }
 $('#peak').textContent=!volumes[mic]?'Muted':level>=0?'Clipping':level+' dB'
 $('#peak').style.color=level>=0?'var(--warning)':''
 $('aside .meter').style.setProperty('--level',Math.min(100,100+level/60*100)+'%')
}
function render(){
 $('#app').innerHTML=page==='new'?home():`<header>${light}${plain('panel-left',"go('new')",'Projects')}</header>
 <header class="title"><div class="row">${plain('undo-2','','Undo')}${plain('redo-2','','Redo')}</div><div style="text-align:center"><b>${escapeText(project)||'Untitled'}</b><br><small>${over?'Voice Over':'Voice Recording'}</small></div>
 <div class="right">${btn(icon('share',16)+' Export',"go('export')")}</div></header>
 <header>${icon('sliders-horizontal',18)}<b>Voice effects</b></header>
 ${inputRail()}${over?videoScreen():audioScreen()}${effects()}${page==='export'?exportSheet():''}`
 if(page!=='new')updateGain()
}
document.addEventListener('keydown',e=>{if(e.key==='Escape'){if(page==='export')go(over?'voice-over':'editor');else{micOpen=false;render()}}})
document.addEventListener('click',e=>{if(micOpen&&!e.target.closest('.menu,.device')){micOpen=false;$('.menu')?.remove()}})
render()
