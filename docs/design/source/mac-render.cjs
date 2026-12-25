const {chromium}=require('./.tools/node_modules/playwright-core')
const files=['new','microphone','recording','voice-over','editor','equalizer','export','gain']
;(async()=>{
 const browser=await chromium.launch({executablePath:'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'})
 try{
 const p=await browser.newPage({viewport:{width:1440,height:900},deviceScaleFactor:2})
 p.on('pageerror',e=>console.error(e))
 for(const [i,name] of files.entries()){
 await p.goto('file://'+process.cwd()+'/mac.html#'+name)
 await p.reload()
 if(i===0)await p.getByText('Voice Over',{exact:true}).click()
 if(name==='gain')await p.locator('#volume [type=range]').focus();await p.waitForTimeout(110)
 console.log(name,await p.evaluate(()=>[document.body.scrollHeight,...[...document.querySelectorAll('button, .chain,main,aside,.stageTitle,header')].filter(e=>e.scrollWidth>e.clientWidth+1||e.scrollHeight>e.clientHeight+1).map(e=>[e.className,e.innerText.slice(0,14),e.scrollHeight-e.clientHeight,e.scrollWidth-e.clientWidth])]))
 await p.screenshot({path:'../mac-0'+(i+1)+'-'+name+'.png'})
 }
 }finally{await browser.close()}
})()
