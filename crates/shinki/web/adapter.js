// SPDX-License-Identifier: GPL-3.0-only
// Runs inside the Manager module worker. VideoFrames never leave the worker.
const slot = /^KaleidoSaves\/([a-zA-Z0-9_-]+)\/([a-zA-Z0-9_-]+)\.sav$/
function initialSaves(pairs) {
  const entries = []
  for (const [path, bytes] of pairs || []) {
    const match = slot.exec(path)
    if (!match) continue
    let binary = ''
    for (let i = 0; i < bytes.length; i += 16384)
      binary += String.fromCharCode(...bytes.slice(i, i + 16384))
    entries.push({ segment: match[1], file_id: match[2], data_b64: btoa(binary) })
  }
  return JSON.stringify({ format: 'sgre-web-saves-v1', entries })
}

class Movie {
  constructor(runtime, info) {
    this.game = runtime
    this.id = info.id
    this.path = info.path
    this.frames = []
    this.samples = []
    this.update(info)
    this.start()
  }
  update(info) {
    this.loop = info.loop
    this.volume = info.volume
    this.paused = !!info.paused
  }
  start() {
    this.time = 0
    this.pending = 0
    this.ended = false
    this.ready = false
    this.source = this.game.movie_stream(this.id)
    this.duration = this.source.duration_ms()
    const error = e => { this.error = e }
    this.video = new VideoDecoder({ output: f => this.frames.push(f), error })
    this.video.configure({ codec:'vp09.00.10.08', optimizeForLatency:true })
    if (this.source.channels()) {
      this.audio = new AudioDecoder({
        error,
        output: data => {
          try {
            const planes = []
            for (let c=0; c<Math.min(2,data.numberOfChannels); ++c) {
              const pcm = new Float32Array(data.numberOfFrames)
              data.copyTo(pcm,{planeIndex:c,format:'f32-planar'})
              planes.push(pcm)
            }
            this.samples.push({planes, offset:0})
          } finally { data.close() }
        }
      })
      this.audio.configure({ codec:'opus', sampleRate:48000, numberOfChannels:this.source.channels() })
    }
  }
  pump() {
    for (let i=0; i<64 && !this.ended && this.frames.length + this.video.decodeQueueSize < 10; i++) {
      this.pending ||= this.source.next_packet()
      if (!this.pending) {
        this.ended = true
        this.video.flush().catch(e => { if (e.name !== 'AbortError') this.error = e })
        this.audio?.flush().catch(e => { if (e.name !== 'AbortError') this.error = e })
        break
      }
      const timestamp = this.source.time_us()
      if (timestamp > (this.time + 350)*1000 && this.ready) break
      const data = this.source.packet_bytes()
      if (this.pending === 1) {
        const type = this.source.key_frame() ? 'key' : 'delta'
        this.video.decode(new EncodedVideoChunk({type, timestamp, data}))
      } else if (this.audio) {
        this.audio.decode(new EncodedAudioChunk({type:'key',timestamp,data}))
      }
      this.pending = 0
    }
  }
  tick(ms) {
    if (this.error) throw this.error
    if (this.paused || this.done) return
    this.pump()
    if (this.ready) this.time += ms
    let frame
    while (this.frames.length && (!this.ready || this.frames[0].timestamp <= this.time*1000)) {
      frame?.close()
      frame = this.frames.shift()
      this.ready = true
    }
    if (frame) {
      try {
        const w = frame.displayWidth, h = frame.displayHeight
        this.ctx ??= new OffscreenCanvas(w,h).getContext('2d',{willReadFrequently:true})
        this.ctx.drawImage(frame,0,0)
        const pixels = this.ctx.getImageData(0,0,w,h).data
        this.game.upload_movie_rgba8(this.id,this.path,w,h,new Uint8Array(pixels.buffer))
      } finally { frame.close() }
    }
    const finished = this.ended && !this.video.decodeQueueSize && !this.frames.length &&
      (!this.duration || this.time >= this.duration)
    if (finished && this.loop) {
      this.free()
      this.start()
      return
    }
    this.game.sync_movie_state(this.id,this.time,this.duration,!finished,finished)
    this.done = finished
  }
  mix(out) {
    if (!this.ready || this.paused) return
    for(let i=0; i<out.length && this.samples.length; i+=2) {
      const block=this.samples[0]
      for(let c=0;c<2;c++){
        const val = (block.planes[c] || block.planes[0])[block.offset]
        out[i+c]=Math.max(-1,Math.min(1,out[i+c]+val*this.volume))
      }
      if(++block.offset===block.planes[0].length) this.samples.shift()
    }
  }
  free() {
    if(this.video.state!=='closed')this.video.close()
    if(this.audio && this.audio.state!=='closed')this.audio.close()
    this.source.free()
    for(const f of this.frames)f.close()
    this.frames.length=this.samples.length=0
  }
}

const vk = { 8:'Backspace',9:'Tab',13:'Enter',16:'ShiftLeft',17:'ControlRight',27:'Escape',
  32:'Space',33:'PageUp',37:'ArrowLeft',38:'ArrowUp',39:'ArrowRight',40:'ArrowDown',49:'Digit1' }
function keyName(code) {
  if(typeof code==='string')return code
  if(code>=65 && code<=90)return 'Key'+String.fromCharCode(code)
  if(code>=112 && code<=123)return 'F'+(code-111)
  return vk[code] || ''
}

export async function open(module, query, host) {
  if(typeof query!=='function')throw Error('CoreKit v4 required')
  if(!globalThis.VideoDecoder || !globalThis.AudioDecoder)
    throw Error('Kaleido needs WebCodecs in a secure worker')
  const files = new Map()
  let exe
  host.paths.forEach((raw,i)=>{
    const path=raw.replaceAll('\\','/').toLowerCase()
    if(path==='sgre_steam.exe')exe=host.files[i]
    if(path.startsWith('wind3d11data/'))files.set(path.slice(13),host.files[i])
  })
  if(!exe || !files.has('script_info.psb.m'))throw Error('Select the Steam SGRE root directory')
  const game=await module.create_game(host.canvas,host.width,host.height,
    new Uint8Array(await exe.arrayBuffer()),host.settings?.language || 'schinese',
    host.sampleRate || 48000, files,initialSaves(host.saves),host.settings?.webgl2===true)
  let last, paused=false, closed=false, released=false
  const movies=new Map()
  const inputs=[]
  const apply=(kind,x,y,code,value)=>{
    if(kind===4 || kind===5)game.on_key_code(keyName(code),kind===4)
    else if(kind===6)game.on_mouse_wheel(value)
    else if(kind===7)game.clear_held_inputs()
    else {
      game.on_mouse_move(x,y)
      if(kind===2 || kind===3)game.on_mouse_button(code===2?2:0,kind===2)
    }
  }
  const mix=out=>{
    if(paused || closed || released)return
    game.render_audio_f32(out)
    for(const m of movies.values())m.mix(out)
  }
  const flush=()=>{
    for(const op of JSON.parse(game.drain_save_ops_json())){
      const path='KaleidoSaves/'+op.segment+'/'+op.file_id+'.sav'
      if(!slot.test(path))throw Error('Invalid save path')
      if(op.op==='delete')host.remove(path)
      else host.write(path,Uint8Array.from(atob(op.data_b64),c=>c.charCodeAt(0)))
    }
  }
  const close=()=>{closed=true}
  const input=(...args)=>{
    if(paused || closed)return
    if(args[0]===1 && inputs.at(-1)?.[0]===1)inputs.pop()
    if(inputs.length<512)inputs.push(args)
    else {inputs.length=0;game.clear_held_inputs()}
  }
  module.bind_worker((k,x,y,key,p)=>input(k===1?(p?4:5):k===2?1:k===3?(p?2:3):k===4?6:7,x,y,key,y),
    mix,host.readSurface,close,host.width,host.height)
  return {
    input,
    resize(w,h){game.resize(w,h)},
    pause(mask){paused=!!mask;last=undefined;inputs.length=0;game.clear_held_inputs()},
    requestClose:close,
    pollEvent(){return closed ? {kind:3,free(){}} : null},
    snapshot:host.readSurface,
    step(now){
      if(paused || closed)return
      const dt=last===undefined ? 1000/60 : Math.min(100,Math.max(0,now-last))
      last=now
      if(inputs.length)apply(...inputs.shift())
      const status=JSON.parse(game.tick_and_render(dt))
      for(const action of status.movies){
        const prior=movies.get(action.id)
        if(action.op==='update')prior?.update(action)
        else {
          prior?.free()
          movies.delete(action.id)
          if(action.op==='start')movies.set(action.id,new Movie(game,action))
        }
      }
      for(const m of movies.values())m.tick(dt)
      if(status.saves_dirty)flush()
      if(status.exit)close()
      module.present_worker(host.canvas.width,host.canvas.height)
    },
    free(){
      if(released)return
      released=true
      try {flush()} finally {
        for(const m of movies.values())m.free()
        module.end_worker()
        game.free()
      }
    }
  }
}
