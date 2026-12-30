import {useCallback,useEffect,useRef,useState} from 'react';
import {Activity, CandlestickChart, Briefcase, Wallet, Menu, X, Eye, EyeOff, LogOut, RefreshCw, Settings, Pause, Play} from 'lucide-react';
import type {TabKey} from './types';
import {useAppStore} from './store';
import {getAccountPayloadError} from './tradeRequests';

type Scan = {seconds:number;paused:boolean;running:boolean;left:number;duration:number;round:number;counts:number[];configured:boolean;symbols:number;failed:boolean;persistent:boolean};
type Account = {free_try:number;total_try_estimate:number;total_pnl_try:number;balances:{asset:string;try_value:number}[];error?:string};
export type Control = ReturnType<typeof useDesk>;
export function useDesk(active:boolean) {
  const [scan,setScan]=useState<Scan>();
  const [issue,setIssue]=useState('');
  const [busy,setBusy]=useState(false);
  const seq=useRef(0);
  const update=useCallback(async (cmd?:Partial<Pick<Scan,'seconds'|'paused'>> & {scan?:boolean})=>{
    const id=++seq.current;
    if(cmd)setBusy(true);
    try{
      const res=await fetch('/api/desk',cmd?{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(cmd)}:{cache:'no-store'});
      if(res.status===401)useAppStore.getState().setAuthenticated(false);
      if(!res.ok)throw Error();
      const data=await res.json();
      if(id===seq.current){setScan(data);setIssue(data.failed?'Son tarama başarısız. Önceki veriler gösteriliyor.':'')}
    }catch{if(id===seq.current)setIssue('Tarama sunucusuna ulaşılamadı.')}
    finally{if(cmd)setBusy(false)}
  },[]);
  useEffect(()=>{
    if(!active){setScan(undefined);return}
    if(busy)return;
    void update();
    const t=setInterval(()=>{if(!document.hidden)void update()},3000);
    const tick=setInterval(()=>setScan(s=>s&&!s.paused&&!s.running?{...s,left:Math.max(0,s.left-1)}:s),1000);
    return ()=>{clearInterval(t);clearInterval(tick);seq.current++};
  },[active,update,busy]);
  return {scan,issue,busy,update};
}

const mobile=[['opp','Fırsatlar',Activity],['chart','Grafik',CandlestickChart],['paper','Paper',Briefcase],['tr','Binance TR',Wallet]] as const;
export function DeskHeader({control,logout}:{control:Control;logout:()=>Promise<void>}) {
  const {scan:s,update,busy,issue}=control;
  const {tab,setTab,snapshot,wsConnected,offline,lastDataAt,accountData}=useAppStore();
  const account = (accountData as Account | null) ?? undefined;
  const [hidden,setHidden]=useState(()=>localStorage.getItem('desk-hide')==='1');
  const [menu,setMenu]=useState(false);
  const [nowMs,setNowMs]=useState(()=>Date.now());
  const dialog=useRef<HTMLDialogElement>(null);
  const [top,setTop]=useState(false);
  const [pinError,setPinError]=useState('');
  const [mlDrift,setMlDrift]=useState<'OK'|'WARN'|'DRIFT'>('OK');
  const pinWindow=useRef<Window|null>(null);
  const [refresh,setRefresh]=useState(0);
  const pipSupported=typeof window!=='undefined'&&Boolean((window as Window & {documentPictureInPicture?:{requestWindow:(o:object)=>Promise<Window>}}).documentPictureInPicture);
  const paper=snapshot?.paper;
  const paperShown = paper?.statistics_count ?? Math.min(200, paper?.closed_total ?? paper?.closed_trades.length ?? 0);
  const tabs:[TabKey,string,string|number,boolean?][]=[
    ['opp','FIRSAT TARAMASI',snapshot?.rows.length ?? '–'],
    ['chart','Grafik','GRF'],['technical','Teknik Analiz','TA'],['ai','SCANNER AI','AI'],
    ['symbols','Semboller',s?.symbols||snapshot?.total_symbols||'–'],
    ['paper','Paper Trade',paper?paper.open_positions.length+'/'+paperShown:'–',paper?.enabled],
    ['tr','Binance TR',account?.balances?.filter(b=>b.asset!=='TRY'&&b.try_value>=50).length??'–',true],
    ['reports','Raporlar',paper ? paperShown : '–']
  ];
  const choose=(t:TabKey)=>{setTab(t);setMenu(false);window.scrollTo(0,0)};
  useEffect(()=>{
    const t=setInterval(()=>{if(!document.hidden)setNowMs(Date.now())},1000);
    return()=>clearInterval(t);
  },[]);
  useEffect(()=>{
    if(!s?.configured || offline){return}
    const abort=new AbortController();
    const read=async()=>{
      const seq = useAppStore.getState().nextAccountSeq();
      try {
        const res = await fetch('/api/tr/account', { signal: abort.signal, cache: 'no-store' });
        if (!res.ok) {
          if (!abort.signal.aborted) {
            useAppStore.getState().applyAccountResult(seq, false, `hesap (HTTP ${res.status})`);
          }
          throw Error();
        }
        const a: unknown = await res.json().catch(() => null);
        if (!abort.signal.aborted) {
          const err = getAccountPayloadError(a);
          useAppStore
            .getState()
            .applyAccountResult(
              seq,
              err === null,
              err,
              a && typeof a === 'object' && !Array.isArray(a) ? (a as Record<string, unknown>) : null,
            );
        }
      } catch {
        if (!abort.signal.aborted) {
          if (useAppStore.getState().accountError === null) {
            useAppStore.getState().applyAccountResult(seq, false, 'hesap (ağ hatası)');
          }
        }
      }
    };
    const onDeskRefresh=()=>void read();
    void read();
    window.addEventListener('desk-refresh',onDeskRefresh);
    const t=setInterval(()=>{if(!document.hidden)void read()},30000);
    return()=>{abort.abort();clearInterval(t);window.removeEventListener('desk-refresh',onDeskRefresh)}
  },[s?.configured,offline,refresh]);
  useEffect(()=>{
    if(offline)return;
    const abort=new AbortController();
    const readMl=async()=>{
      try{
        const res=await fetch('/api/ml/status',{signal:abort.signal,cache:'no-store'});
        if(!res.ok)return;
        const data=await res.json();
        const st=data?.drift_status;
        if(!abort.signal.aborted&&(st==='OK'||st==='WARN'||st==='DRIFT'))setMlDrift(st);
      }catch{}
    };
    void readMl();
    const t=setInterval(()=>{if(!document.hidden)void readMl()},60000);
    return()=>{abort.abort();clearInterval(t)};
  },[offline,refresh]);
  const run=useCallback(()=>{
    if(offline||(typeof navigator!=='undefined'&&navigator.onLine===false))return;
    if(!busy&&!s?.running){void update({scan:true});setRefresh(n=>n+1);window.dispatchEvent(new Event('desk-refresh'))}
  },[busy,s?.running,update,offline]);
  useEffect(()=>{
    const keys=(e:KeyboardEvent)=>{
      if(e.repeat||e.altKey||e.ctrlKey||e.metaKey||menu||(e.target as HTMLElement)?.closest('input,textarea,select,[contenteditable],dialog'))return;
      if(e.key==='F5'||e.key.toLowerCase()==='r'){e.preventDefault();run()}
      const spaceActivatesControl = (e.target as HTMLElement)?.closest('button,summary,a,[role="button"],[role="region"]');
      if(e.code==='Space'&&!spaceActivatesControl&&s&&!busy&&!offline){e.preventDefault();void update({paused:!s.paused})}
    };
    window.addEventListener('keydown',keys);return()=>window.removeEventListener('keydown',keys)
  },[run,s,busy,update,menu,offline]);
  useEffect(()=>{if(menu){if(!dialog.current?.open)dialog.current?.showModal()}else if(dialog.current?.open){dialog.current.close()}},[menu]);
  useEffect(()=>()=>pinWindow.current?.close(),[]);
  const pin=async()=>{
    if(top){pinWindow.current?.close();return}
    try{
      const api=(window as Window & {documentPictureInPicture?:{requestWindow:(o:object)=>Promise<Window>}}).documentPictureInPicture;
      if(!api)throw Error();
      const w=await api.requestWindow({width:1120,height:680});
      pinWindow.current=w;
      const iframe=w.document.createElement('iframe');
      iframe.src='/?tab='+tab+'&floating=1';
      iframe.style.cssText='border:0;width:100%;height:100dvh;display:block';
      w.document.body.style.margin='0';w.document.body.appendChild(iframe);
      setTop(true);w.addEventListener('pagehide',()=>setTop(false));
    }catch{setPinError('Bu tarayıcı üstte tutulan pencereyi desteklemiyor.')}
  };
  const status=offline?'ÇEVRİMDIŞI':s?.failed?'HATA':s?.running?'TARANIYOR':s?.paused?'DURAKLATILDI':wsConnected?'CANLI':'BAĞLANIYOR';
  const dataAgeSec=lastDataAt==null?null:Math.max(0,Math.floor((nowMs-lastDataAt)/1000));
  const dataAgeLabel=dataAgeSec==null?'Veri yok':`Veri: ${dataAgeSec}sn önce`;
  const dataAgeStale=dataAgeSec==null||dataAgeSec>15;
  const money=(v?:number)=>hidden?'•••••':v==null?'—':v.toFixed(2);
  const actions=<>
    <button
      type="button"
      onClick={()=>choose('ml')}
      aria-pressed={tab==='ml'}
      className={mlDrift==='DRIFT'?'ml-drift':mlDrift==='WARN'?'ml-warn':undefined}
      title={mlDrift==='DRIFT'?'ML modelinde drift (sapma) tespit edildi':mlDrift==='WARN'?'ML performans uyarısı':undefined}
    >ML Takip{mlDrift==='DRIFT'?' !':mlDrift==='WARN'?' •':''}</button>
    <button type="button" onClick={()=>choose('settings')} aria-pressed={tab==='settings'}>Ayarlar</button>
    {window.self===window.top&&<button
      type="button"
      aria-pressed={top}
      disabled={!pipSupported}
      title={!pipSupported?'Bu tarayıcı üstte tutma penceresini (Document Picture-in-Picture) desteklemiyor.':top?'Üstte tutulan pencereyi kapat':'Pencereyi diğer uygulamaların üstünde tut'}
      onClick={pin}
    >Üstte Tut</button>}
    <button type="button" disabled={!s||busy} onClick={()=>void update({paused:!s?.paused})}>{s?.paused?'Devam':'Duraklat'}</button>
    <button type="button" className="primary" disabled={busy||s?.running||offline} onClick={run}>Yenile</button>
    <button type="button" onClick={logout} aria-label="Oturumu kapat" title="Oturumu kapat"><LogOut size={14}/></button>
  </>;
  return <>
    <header className="desk-header">
      <div className="desk-title"><i className={status==='CANLI'?'up':'gold'} /> <img src="/scanner-logo.png" width={22} height={22} alt=""/>
        <strong>CRYPTO SCANNER PRO</strong>
        <span className={'status '+(status==='CANLI'?'up':s?.failed||offline?'down':'gold')}>{status}</span>
        <span className={'status data-age '+(dataAgeStale?'gold':'muted')}>{dataAgeLabel}</span>
        <span className={'api status '+(account?'up':'muted')}>API: {account?'Bağlı':s?.configured?'Kontrol':'Kapalı'}</span>
        <div className="desk-tools">{actions}</div>
        <div className="phone-tools"><button type="button" aria-label={s?.paused?'Devam':'Duraklat'} disabled={!s||busy} onClick={()=>void update({paused:!s?.paused})}>{s?.paused?<Play size={16}/>:<Pause size={16}/>}</button>
        <button type="button" aria-label="Yenile" onClick={run} disabled={busy||s?.running||offline}><RefreshCw size={16}/></button></div>
      </div>
      <div className="scan-progress"><div style={{width:(s&&!s.paused?Math.min(100,100*s.left/s.seconds):0)+'%'}}/></div>
      <div className="desk-navigation">
      <nav className="desktop-tabs" aria-label="Ana sekmeler">{tabs.map(([key,name,count,positive])=><button type="button" key={key} aria-current={tab===key?'page':undefined} className={positive?'up':'gold'} onClick={()=>choose(key)}>{name}  [{count}]</button>)}</nav>
      {tab!=='tr'&&<div className="desk-balances">
        <span>Serbest TRY: <b className="up">{money(account?.free_try)} TRY</b></span>
        <span>Bakiye: <b>{money(account?.total_try_estimate)} TRY</b></span>
        <b className={(account?.total_pnl_try??0)<0?'down':'up'}>{money(account?.total_pnl_try)} TL</b>
        <button type="button" onClick={()=>{localStorage.setItem('desk-hide',hidden?'0':'1');setHidden(!hidden)}} aria-label={hidden?'Bakiyeyi göster':'Bakiyeyi gizle'}>{hidden?<Eye size={14}/>:<EyeOff size={14}/>}</button>
      </div>}
      </div>
      <div className="desk-stats">{['Sinyal','Güçlü (YÜKSELİR)','A+','Roket','Temiz'].map((name,i)=><span key={name}>{name}: <b>{s?.counts?.[i]??'—'}</b></span>)}
        <span>Tur: <b>#{s?.round??0}</b></span><span className="push">Son: <b>{snapshot?.scanned_at_wall??'—'}</b></span><span>Süre: <b>{typeof s?.duration==='number'?s.duration.toFixed(2):'—'}sn</b></span><span>Sonraki: <b className="gold">{s&&!s.paused&&!s.running?s.left+'sn':'—'}</b></span>
      </div>
    </header>
    {(issue||pinError)&&<div className="desk-warning" role="status">{issue||pinError}{pinError&&<button type="button" onClick={()=>setPinError('')}>Kapat</button>}</div>}
    <nav aria-label="Mobil sekmeler" className="phone-tabs">
      {mobile.map(([id,name,Icon])=><button type="button" key={id} aria-current={tab===id?'page':undefined} onClick={()=>choose(id)}><Icon size={19}/>{name}</button>)}
      <button type="button" aria-expanded={menu} className={!mobile.some(([key])=>key===tab)?'gold':''} onClick={()=>setMenu(true)}><Menu size={19}/>Menü</button>
    </nav>
    <dialog className="desk-menu" ref={dialog} onCancel={()=>setMenu(false)} aria-label="Tüm bölümler" onClick={e=>{if(e.target===dialog.current)setMenu(false)}}>
      <div><div className="menu-heading"><Settings size={17}/><b>Tüm bölümler</b><button type="button" className="push" aria-label="Kapat" onClick={()=>setMenu(false)}><X size={18}/></button></div>
      {tabs.map(([key,name,count])=><button type="button" key={key} aria-current={tab===key?'page':undefined} onClick={()=>choose(key)}>{name}<span>{count}</span></button>)}
      <div className="menu-tools">{actions}</div></div>
    </dialog>
    <footer className="desk-footer"><span>Satıra tıkla: Grafik　•　Sağ tık: İşlemler　•　F5/R: Yenile　•　Boşluk: Duraklat</span><span>{s?.persistent?'PostgreSQL':'Geçici bellek'}　•　{wsConnected?'WebSocket bağlı':'Bağlantı bekleniyor'}</span></footer>
  </>
}

