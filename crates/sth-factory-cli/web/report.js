'use strict';
const $ = id => document.getElementById(id);
let data = JSON.parse($('payload').textContent);
const live = data === null;
const key = location.hash.slice(1);
if (live && key) history.replaceState(null, '', '/');
let lang = navigator.language.startsWith('fr') ? 'fr' : 'en';
let selected, attempt, tab, toastTimer;
const text = (en,fr) => lang === 'fr' ? fr : en;
const strings = {
  succeeded:['Passed','Réussi'],failed:['Failed','Échec'],blocked:['Blocked','Bloqué'],
  timed_out:['Timed out','Délai dépassé'],cancelled:['Cancelled','Annulé'],running:['Running','En cours'],
  interrupted:['Interrupted','Interrompu'],paused:['Paused','En pause'],pending:['Pending','En attente'],
  not_started:['Not started','Non démarré'],unknown:['Unknown','Inconnu'],
  edit:['Editor','Édition'],check:['Check','Test'],review:['Review','Revue'],fixture:['Fixture','Exemple'],
  money:['Prices or financial calculations','Prix ou calculs financiers'],
  access:['Access or permissions','Accès ou permissions'],
  personal_data:['Personal information','Données personnelles'],
  deployment:['Deployment or CI','Déploiement ou CI'],database:['Data migrations','Migration de données'],
  dependencies:['Dependencies','Dépendances'],tests:['Tests may have been weakened','Tests potentiellement affaiblis'],
  changes:['Changes requested','Corrections demandées'],credentials:['Possible credentials. Patch hidden.','Identifiants possibles. Patch masqué.'],
  no_checks:['No successful check','Aucun test réussi'],metadata:['Metadata only','Métadonnées seules'],
  size:['Large patch. Inspect it locally.','Fichier volumineux. Ouvrez-le localement.'],
  binary:['Binary patch. Inspect it locally.','Patch binaire. Inspectez-le localement.'],
  patch:['Changes','Modifications'],delta:['Task alone','Tâche seule'],report:['Report','Compte rendu'],logs:['Logs','Journaux'],
  history:['Attempts','Tentatives'],started:['Started','Début'],finished:['Finished','Fin'],
  run_started:['Run started','Lancement'],setup_finished:['Copies ready','Copies prêtes'],
  run_finished:['Run finished','Fin de l’exécution'],check_failed:['Check failed','Test en échec'],
  reopened:['Reopened','Réouverture'],retrying:['Retrying','Nouvel essai'],resumed:['Resumed','Reprise'],
  run_resumed:['Recovered','Récupération'],review_failed:['Changes requested','Corrections demandées']
};
const t = name => Object.hasOwn(strings,name) ? text(...strings[name]) : name;
const icons = {
  succeeded:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M8 12l3 3 5-6',
  failed:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M9 9l6 6m0-6-6 6',
  clock:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 7v5l3 2',
  alert:'M10.3 4a2 2 0 0 1 3.4 0l8 14a2 2 0 0 1-1.7 3H4a2 2 0 0 1-1.7-3z M12 9v4m0 3v.3',
  edit:'M4 16 16.5 3.5a2 2 0 0 1 3 0l1 1a2 2 0 0 1 0 3L8 20l-5 1z M14.5 5.5l4 4',
  check:'M9 3h6m-5 0v7L4 19q-.5 2 1.5 2h13q2 0 1.5-2l-6-9V3 M8 14h8',
  review:'M2 12q10-16 20 0-10 16-20 0 M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  branch:'M6 4v11m3 3a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M21 6a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M18 9q0 7-10 7',
  shield:'M12 2q4 3 8 3v7q0 6-8 10-8-4-8-10V5q4 0 8-3 M8 12l3 3 5-6',
  print:'M6 9V3h12v6M6 18H3v-8h18v8h-3M6 15h12v6H6z M17 12h1',
  moon:'M20 14A9 9 0 0 1 10 3a9 9 0 1 0 10 11z',
  sun:'M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0 M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1',
  copy:'M9 9h11v12H9z M5 16H3V3h11v2',
  save:'M12 3v12m-5-5 5 5 5-5 M4 16v5h16v-5',
  file:'M6 3h8l5 5v13H5V3h1 M14 3v5h5 M9 12h6m-6 4h4',
  down:'M6 9l6 6 6-6',play:'M6 4v16l13-8z'
};
function el(tag,cls='',...items) {
  const node=document.createElement(tag);
  if(cls) node.className=cls;
  node.append(...items.filter(v=>v!=null));
  return node;
}
function svg(tag,attrs) {
  const node=document.createElementNS('http://www.w3.org/2000/svg',tag);
  for(const [name,value] of Object.entries(attrs)) node.setAttribute(name,value);
  return node;
}
function icon(name,cls=''){
  const node=svg('svg',{viewBox:'0 0 24 24',class:'icon '+cls,'aria-hidden':true});
  node.append(svg('path',{d:Object.hasOwn(icons,name)?icons[name]:icons.clock}));
  return node;
}
function button(label,fn,cls='',...items) {
  const node=el('button',cls,...(items.length?items:[label]));
  node.type='button'; node.title=label; node.setAttribute('aria-label',label);
  node.onclick=fn;
  return node;
}
const tone=s=>s==='succeeded'?'good':['failed','timed_out','cancelled','interrupted'].includes(s)?'bad':s==='running'?'busy':'wait';
const statusIcon=s=>icon(({good:'succeeded',bad:'failed',busy:'play'})[tone(s)]||'clock',tone(s));
const badge=s=>el('span','badge '+tone(s),statusIcon(s),t(s));
function seconds(n) {
  if(!Number.isFinite(n))return '—';
  if(n<1)return Math.round(n*1000)+' ms';
  if(n>=60)return Math.floor(n/60)+' min '+Math.floor(n%60)+' s';
  return n.toLocaleString(lang,{maximumFractionDigits:1})+' s';
}
const current=()=>data.tasks.find(item=>item.id===selected);
function changeTask(id,number,openTab) {
  selected=id; attempt=number; tab=openTab;
  renderFlow(); renderDetail(); renderChecks();
  const element=$('detail');
  if(element.getBoundingClientRect().top>window.innerHeight-180 || element.getBoundingClientRect().top<0)element.scrollIntoView({block:'start'});
}
function renderSummary(){
  const titles={
    succeeded:['Run passed','Exécution réussie'],failed:['Run failed','Échec de l’exécution'],
    running:['Run in progress','Exécution en cours'],interrupted:['Run interrupted','Exécution interrompue'],
    cancelled:['Run cancelled','Exécution annulée'],paused:['Run paused','Exécution en pause']
  };
  const metric=(value,label)=>el('div','metric',el('b','',value),el('small','',label));
  const ok=data.tasks.filter(item=>item.status==='succeeded').length;
  const retries=data.tasks.reduce((n,item)=>n+Math.max(0,item.attempts-1),0);
  const title=Object.hasOwn(titles,data.status)?text(...titles[data.status]):t(data.status);
  const date=new Date(data.started*1000).toLocaleString(lang,{dateStyle:'medium',timeStyle:'short'});
  const branch=el('span','inline',icon('branch'),el('code','',(data.base||'—').slice(0,10)));
  branch.title=data.base||'';
  document.title=title+' · STH Factory';
  $('summary').replaceChildren(
    el('div','',el('div','title',statusIcon(data.status),el('h1','',title)),
      el('div','meta',branch,el('span','inline',icon('clock'),date))),
    el('div','metrics',metric(ok+' / '+data.tasks.length,text('Tasks passed','Tâches réussies')),
      metric(seconds(data.duration),text('Elapsed','Durée')),metric(retries,text('Retries','Relances'))));
}


function drawEdges(){
  const stages=$('stages');
  $('edges')?.remove();
  if(!data || data.tasks.length>150)return;
  const layer=svg('svg',{id:'edges',width:stages.scrollWidth,height:stages.scrollHeight,'aria-hidden':true});
  const rect=stages.getBoundingClientRect();
  const positions=new Map([...stages.querySelectorAll('button')].map(b=>[b.dataset.task,b.getBoundingClientRect()]));
  for(const task of data.tasks){
    const target=positions.get(task.id);
    for(const id of task.depends_on){
      const source=positions.get(id);
      if(!source || !target) continue;
      const vertical=matchMedia('(max-width:760px)').matches;
      const x=(vertical?source.left+source.width/2:source.right)-rect.left;
      const y=(vertical?source.bottom:source.top+source.height/2)-rect.top;
      const x2=target.left+(vertical?target.width/2:0)-rect.left;
      const y2=target.top+(vertical?0:target.height/2)-rect.top;
      const mid=vertical?(y+y2)/2:(x+x2)/2,trace=task.id===selected||id===selected;
      const bend=vertical?[x,mid,x2,mid]:[mid,y,mid,y2];
      layer.append(svg('path',{d:'M'+x+' '+y+' C'+bend.join(' ')+' '+x2+' '+y2,class:trace?'trace':''}));
      layer.append(svg('circle',{cx:x2-(vertical?0:3),cy:y2-(vertical?3:0),r:3,fill:trace?'var(--hot)':'var(--track)'}));
    }
  }
  stages.prepend(layer);
}
function renderFlow(){
  $('flow-title').textContent=text('Execution graph','Plan d’exécution');
  $('flow-stats').textContent=data.workers+text(' workers',' postes')+'   ·   '+data.max_attempts+text(' attempts max',' essais max')+'   ·   '+seconds(data.run_timeout);
  const stages=$('stages'),groups=new Map();
  stages.replaceChildren();
  for(const task of data.tasks){
    if(!groups.has(task.stage))groups.set(task.stage,el('div','stage'));
    const retry=task.attempts>1?el('span','retry','×'+task.attempts):null;
    const sub=el('span','sub',t(task.role),task.duration>0?' · '+seconds(task.duration):null,retry);
    const label=task.id+' · '+t(task.role)+' · '+t(task.status);
    const b=button(label,()=>changeTask(task.id),'task'+(selected===task.id?' active':''),
      el('span','tile '+task.role,icon(task.role)),el('span','rail',el('strong','',task.id),sub),statusIcon(task.status));
    b.setAttribute('aria-pressed',String(selected===task.id));
    b.dataset.task=task.id;
    b.onclick=()=>{changeTask(task.id);$('stages').querySelector('.active')?.focus({preventScroll:true});};
    groups.get(task.stage).append(b);
  }
  stages.append(...groups.values());
  drawEdges();
  const active=stages.querySelector('.active');
  if(active){
    const map=$('map'),box=map.getBoundingClientRect(),card=active.getBoundingClientRect();
    if(card.left<box.left||card.right>box.right)map.scrollLeft+=card.x-box.x+(card.width-box.width)/2;
    if(card.top<box.top||card.bottom>box.bottom)map.scrollTop+=card.y-box.y+(card.height-box.height)/2;
  }
}
function toast(message){
  clearTimeout(toastTimer);
  $('notice').textContent=message;
  $('notice').hidden=false;
  toastTimer=setTimeout(()=>$('notice').hidden=true,2400);
}
async function copy(value){
  try{await navigator.clipboard.writeText(value);toast(text('Copied','Copié'));}
  catch{toast(text('Clipboard unavailable. Select the text to copy it.','Presse-papiers indisponible. Sélectionnez le texte à copier.'));}
}
async function savePatch(hash,patch,id){
  const bytes=new TextEncoder().encode(patch.text);
  const digest=new Uint8Array(await crypto.subtle.digest('SHA-256',bytes));
  const actual=Array.from(digest,b=>b.toString(16).padStart(2,'0')).join('');
  if(actual!==hash){toast(text('Patch changed. Export refused.','Patch modifié. Export refusé.'));return;}
  const a=el('a');
  a.href=URL.createObjectURL(new Blob([bytes],{type:'text/plain;charset=UTF-8'}));
  a.download=id+'-'+hash.slice(0,8)+'.patch';
  a.click(); setTimeout(()=>URL.revokeObjectURL(a.href),10000);
}
function diff(box,value){
  let view,code,before=0,after=0,inHunk=false;
  const lines=value.split('\n');
  if(lines.at(-1)==='')lines.pop();
  for(const raw of lines){
    const line=raw.replace(/\r$/,'');
    if(line.startsWith('diff --git ')){
      const name=line.split(' b/').slice(-1)[0].replace(/^diff --git /,'');
      code=el('div'); view=el('div','fileview',el('div','file',icon('file'),name),el('div','code',code));
      box.append(view); inHunk=false; continue;
    }
    if(!code)continue;
    if(!inHunk && /^(index |--- |\+\+\+ )/.test(line))continue;
    const hunk=line.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/);
    let kind='hunk',old='',next='';
    if(hunk) {before=Number(hunk[1]);after=Number(hunk[2]);inHunk=true;}
    else if(inHunk&&!line.startsWith('\\')){
      const add=line.startsWith('+'),del=line.startsWith('-');
      kind=add?'add':del?'del':'context';
      if(!add)old=before++;
      if(!del)next=after++;
    }
    code.append(el('div','line '+kind,el('span','num',old),el('span','num',next),el('code','',line)));
  }
}
function renderPatch(body,task,record,latest){
  const hash=record[tab],patch=Object.hasOwn(data.patches,hash)?data.patches[hash]:null;
  if(!patch || !patch.bytes) {
    body.append(el('p','',text('No recorded changes for this attempt.','Aucun changement enregistré pour cet essai.')));return;
  }
  const action=el('div','action');
  action.append(button(text('Copy digest','Copier l’empreinte'),()=>copy(hash),'',icon('copy'),'SHA-256'));
  if(data.verified && latest && tab==='patch' && data.status==='succeeded' && patch.text && crypto.subtle){
    const label=text('Save patch','Enregistrer');
    action.append(button(label,()=>savePatch(hash,patch,task.id),'',icon('save'),label));
  }
  body.append(el('div','counts',el('span','chip',patch.files+text(patch.files===1?' file':' files',patch.files===1?' fichier':' fichiers')),
    el('span','good','+'+patch.added),el('span','bad','−'+patch.removed),action));
  if(!latest)body.append(el('div','alert',text('Archived attempt. This version was superseded.','Essai archivé. Une autre version l’a remplacé.')));
  if(patch.hidden)body.append(el('p','',t(patch.hidden)));
  else diff(body,patch.text);
  if(patch.test_warnings) body.append(el('div','alert',t('tests'),...patch.warnings.map(s=>el('p','',s))));
  body.append(el('code','hash','SHA-256  '+hash));
}
function renderDetail(){
  const task=current(), history=task.history;
  const record=history[attempt]||history.at(-1),latest=record===history.at(-1);
  const results=$('detail');
  const label=el('div','path',el('h2','',task.id),badge(record?.status||task.status));
  const meta=el('div','kicker',t(task.role)+' · '+task.runtime+' · '+seconds(record?.duration??task.duration));
  const attempts=el('div','attempts');
  if(history.length>1){
    attempts.append(text('Attempt','Essai'));
    history.forEach((v,i)=>{
      const name='#'+v.number;
      attempts.append(button(name+' · '+t(v.status),()=>{attempt=i;tab=undefined;renderDetail();$('detail').querySelector('.attempts .selected')?.focus({preventScroll:true});},record===v?'selected':'',statusIcon(v.status),name));
    });
  }
  const head=el('div','head',el('div','',label,meta),attempts);
  results.replaceChildren(head);
  const body=el('div','section');
  if(!record){
    body.append(el('p','',text('Verified results will appear when the run finishes.','Les résultats vérifiés apparaîtront en fin d’exécution.')));
    results.append(body);return;
  }
  const tabs=el('div','tabs');
  const choices=['patch'];
  if(task.depends_on.length && record.delta && record.delta!==record.patch && task.role==='edit') choices.push('delta');
  if(record.report||record.verdict)choices.push('report');
  if(record.error||record.stdout||record.stderr)choices.push('logs');
  if(history.length>1)choices.push('history');
  if(!choices.includes(tab)){
    tab=choices.includes('logs') && (record.status==='failed'||!record.patch||!data.patches[record.patch]?.bytes)?'logs':
        choices.includes('report')&&task.role==='review'?'report':'patch';
  }
  for(const name of choices){
    const b=button(t(name),()=>{tab=name;renderDetail();$('detail').querySelector('.tabs .selected')?.focus({preventScroll:true});},name===tab?'selected':'');
    b.setAttribute('aria-pressed',String(name===tab));tabs.append(b);
  }
  results.append(tabs,body);
  if(tab==='patch'||tab==='delta')renderPatch(body,task,record,latest);
  if(tab==='report'){
    if(record.verdict)body.append(el('div','group',badge(record.verdict.pass?'succeeded':'failed'),
      record.verdict.escalate?el('span','chip',icon('alert'),text('Human review requested','Avis humain demandé')):null));
    if(record.report)body.append(el('pre','prose',record.report));
  }
  if(tab==='logs'){
    for(const name of ['error','stdout','stderr']){
      if(record[name])body.append(el('h3','kicker',name==='error'?text('Diagnostic','Diagnostic'):name),el('pre',name==='error'?'message':'prose',record[name]));
    }
  }
  if(tab==='history'){
    history.forEach((v,i)=>{
      body.append(button('#'+v.number,()=>changeTask(task.id,i),'inline',statusIcon(v.status),'#'+v.number+' · '+t(v.status)+' · '+seconds(v.duration)));
      const info=v.error||v.report||v.stderr||v.stdout;
      if(info)body.append(el('pre',v.status==='failed'?'message':'prose',info));
    });
  }
}


function renderChecks(){
  const target=$('checks');
  target.replaceChildren(el('div','head',el('h2','',text('Before integration','Avant intégration'))));
  if(data.attention.length){
    const warnings=el('div','alert',el('div','flag',icon('alert'),text('Needs your attention','À vérifier')));
    const notes=data.attention.filter(key=>key!=='review').map(t);
    if(notes.length)warnings.append(el('p','',notes.join(' · ')));
    for(const task of data.tasks){
      if(task.history.at(-1)?.verdict?.escalate)warnings.append(button(text('Read the review','Lire la revue')+' · '+task.id,()=>changeTask(task.id,undefined,'report')));
    }
    target.append(warnings);
  }
  if(data.reason)target.append(el('pre','message',data.reason));
  const line=(i,kind,message)=>target.append(el('div','control',icon(i,kind),el('span','',message)));
  if(data.source_unchanged===true)line('succeeded','good',text('Original checkout unchanged','Dépôt source intact'));
  else if(data.source_unchanged===false)line('failed','bad',text('Original checkout changed','Dépôt source modifié'));
  else line('clock','wait',text('Source state unconfirmed','État du dépôt à confirmer'));
  if(data.verified)line('succeeded','good',text('Evidence digests verified','Empreintes vérifiées'));
  else line('clock','wait',text('Awaiting final verification','Vérification en attente'));
  line('shield',data.sandbox?'good':'wait',data.sandbox?(data.isolation==='container'?text('Offline container','Conteneur hors ligne'):text('OS sandbox','Bac à sable système')):text('No full OS sandbox','Sans isolation système complète'));
  const check=data.tasks.find(task=>task.id===selected);
  if(check?.depends_on.length){
    const block=el('div','section',el('h3','kicker',text('Inputs to ','Entrées de ')+selected));
    for(const id of check.depends_on)block.append(button(id,()=>changeTask(id),'',icon('branch'),id));
    target.append(block);
  }
}
function renderHistory(){
  const history=$('history');
  $('events').querySelector('summary').replaceChildren(text('Event log','Journal des événements'),icon('down'));
  history.replaceChildren();
  for(const event of data.events.slice(-400).reverse()){
    const content=[el('time','',seconds(event.at)),el('span','',event.task?event.task+' · ':'',t(event.event),event.status?' · '+t(event.status):'')];
    history.append(event.task?button(event.task,()=>changeTask(event.task),'',...content):el('div','event',...content));
  }
}
function controls(){
  document.documentElement.lang=lang;
  $('mode').textContent=live?text('Live monitor','Suivi en direct'):text('Run review','Revue d’exécution');
  $('lang').textContent=text('FR','EN'); $('lang').title=text('Français','English');
  const dark=document.documentElement.dataset.theme==='dark';
  $('theme').replaceChildren(icon(dark?'sun':'moon'));
  $('theme').title=dark?text('Light theme','Thème clair'):text('Dark theme','Thème sombre');
  $('theme').setAttribute('aria-label',$('theme').title);
  $('print').title=text('Print current view','Imprimer la vue actuelle');
  $('print').setAttribute('aria-label',$('print').title);
  $('print').replaceChildren(icon('print'),el('span','',text('Print','Imprimer')));
}
function render(){
  controls();
  if(!data)return;
  $('app').hidden=false;
  if(!current()){selected=data.recommended;tab=undefined;attempt=undefined;}
  renderSummary();renderFlow();renderDetail();renderChecks();renderHistory();
  document.querySelector('footer').replaceChildren(
    el('span','',text('Read-only review. Nothing is merged or published.','Consultation seule. Aucune fusion ni publication.')),
    el('span','',data.metadata_only?t('metadata')+' · ':data.include_logs?t('logs')+' · ':null,'STH Factory '+data.version));
}
$('lang').onclick=()=>{lang=text('fr','en');render();};
$('theme').onclick=()=>{const doc=document.documentElement;doc.dataset.theme=doc.dataset.theme==='dark'?'light':'dark';controls();};
$('print').onclick=()=>window.print();
new ResizeObserver(drawEdges).observe($('stages'));
async function refresh(){
  try{
    if(!/^[a-f0-9]{32}$/.test(key))throw Error();
    const response=await fetch('/snapshot',{headers:{Authorization:'Bearer '+key},cache:'no-store',redirect:'error',credentials:'omit'});
    if(!response.ok)throw Error();
    const next=await response.json();
    if(data?.supervisor_active&&!next.supervisor_active)selected=undefined;
    data=next;render();$('error').hidden=true;
  }catch{
    $('error').textContent=text('Update failed. Open the full private URL or run verify locally.','Mise à jour impossible. Ouvrez l’URL privée complète ou lancez verify en local.');
    $('error').hidden=false;
  }
  if(!data || data.supervisor_active || $('error').hidden===false) setTimeout(refresh,1500);
}
render();
if(live)refresh();
