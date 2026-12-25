const {chromium}=require('./.tools/node_modules/playwright-core'),assert=require('node:assert/strict')
;(async()=>{
 const b=await chromium.launch({executablePath:'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'})
 try{
 const p=await b.newPage({viewport:{width:1440,height:900}})
 const errors=[]
 p.on('pageerror',e=>errors.push(e.message));p.setDefaultTimeout(2000)
 await p.goto('file://'+process.cwd()+'/mac.html')
 await p.click('.device');await p.click('.menu button:nth-child(2)')
 assert.match(await p.innerText('.device'),/MacBook/)
 await p.fill('#volume input[type=number]','98');await p.keyboard.press('Tab')
 assert.equal(await p.innerText('#peak'),'Clipping')
 await p.fill('#volume input[type=range]','56');assert.equal(await p.innerText('#peak'),'-21 dB')
 assert.equal(await p.innerText('#s0'),'+3 dB')
 for(let i=0;i<8;i++){
 const stage=p.locator('.stage').nth(i)
 await stage.locator('.plain').first().click()
 assert.equal(await p.evaluate(()=>document.body.scrollHeight),900)
 if(i===0){await p.fill('.parameters input[type=range]','-6');assert.equal(await p.innerText('#s0'),'-6 dB');assert.equal(await p.innerText('#peak'),'-21 dB')}
 else{const inputs=stage.locator('input[type=range]');assert.equal(await inputs.count(),[0,2,1,4,3,5,3,2][i]);for(const range of await inputs.all()){await range.press('ArrowRight')}}
 await stage.locator('.switch').click();await stage.locator('.switch').click()
 if(i===4){const c=await p.locator('[data-band="1"]').boundingBox();await p.mouse.move(c.x+5,c.y+5);await p.mouse.down();await p.mouse.move(c.x+30,c.y+12);await p.mouse.up();assert.notEqual(await p.evaluate(()=>state.bands[1][0]),851)}
 }
 await p.selectOption('[aria-label="Voice preset"]',{index:0})
 assert.equal(await p.inputValue('#volume input[type=range]'),'56')
 await p.click('.device');await p.click('.menu button:first-child')
 assert.equal(await p.inputValue('#volume input[type=range]'),'68')
 await p.fill('#volume input[type=range]','0');assert.equal(await p.innerText('#peak'),'Muted')
 await p.click('.seg button:first-child')
 assert.match(await p.innerText('.output'),/Original/)
 await p.click('.transport button:last-child')
 await p.click('.takes button:nth-child(2)')
 await p.click('header button:has-text("Export")')
 await p.click('button:has-text("Cancel")')
 assert.deepEqual(errors,[])
 console.log('Mic picker, gain, all stages, EQ drag, bypass, preset, A/B, editor, takes and export sheet passed.')
 }finally{await b.close()}
})()
