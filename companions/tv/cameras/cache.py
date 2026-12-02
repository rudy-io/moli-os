"""Optional TV image cache. Reading this service never wakes a battery camera."""
import argparse
import base64
import hashlib
import hmac
import http.client
import io
import json
import logging
import math
import os
from pathlib import Path
import re
import ssl
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlencode, urlsplit
from PIL import Image

MAX_IMAGE = 2 * 1024 * 1024
ID = re.compile(r'[a-z][a-z0-9-]{0,23}\Z')
LOG = logging.getLogger('camera-cache')

def valid_image(data):
    if not (isinstance(data,bytes) and 100<=len(data)<=MAX_IMAGE and data[:3]==b'\xff\xd8\xff' and data[-2:]==b'\xff\xd9'):return False
    try:
        with Image.open(io.BytesIO(data)) as picture:
            if picture.format!='JPEG' or min(picture.size)<=0 or max(picture.size)>8192 or picture.width*picture.height>20_000_000:return False
            picture.load()
        return True
    except Exception:return False

class ImageStore:
    def __init__(self, root):
        self.root=Path(root);self.root.mkdir(parents=True,exist_ok=True)
        self.lock=threading.RLock();self.records={}
        for path in self.root.glob('*.json'):
            if not ID.fullmatch(path.stem) or path.is_symlink() or path.stat().st_size > MAX_IMAGE*2:continue
            try:
                r=json.loads(path.read_text());image=base64.b64decode(r['image'],validate=True)
                if not valid_image(image) or not isinstance(r['capturedAt'],int) or r['capturedAt']<=0:continue
                r['image']=image;self.records[path.stem]=r
            except (ValueError,KeyError,OSError):continue
    def put(self,key,image,captured_at,persist=True):
        if not ID.fullmatch(key) or not valid_image(image) or not isinstance(captured_at,int) or captured_at<=0:raise ValueError('Invalid image')
        with self.lock:
            previous=self.records.get(key,{})
            revision=max(captured_at,previous.get('revision',0)+1)
            record={'capturedAt':captured_at,'revision':revision,'image':image}
            if persist:
                path=self.root/(key+'.json');tmp=self.root/(key+'.pending')
                data={**record,'image':base64.b64encode(image).decode('ascii')}
                # One atomic envelope keeps image and time together across power loss.
                with open(tmp,'w',encoding='utf-8') as f:
                    json.dump(data,f,separators=(',',':'));f.flush();os.fsync(f.fileno())
                os.chmod(tmp,0o600);os.replace(tmp,path)
            self.records[key]=record
    def get(self,key):
        with self.lock:
            r=self.records.get(key)
            return {k:v for k,v in r.items() if k!='image'} if r else None
    def image(self,key,revision=None):
        with self.lock:
            r=self.records.get(key)
            if not r or (revision is not None and revision!=r['revision']):return None
            return r['image']

class PassageGate:
    def __init__(self,uid):self.uid=uid;self.last=None;self.attempt=-math.inf
    def reset(self):self.last=None
    def awake(self,row):
        return bool(row and row.get('uid')==self.uid and row.get('online')==1 and row.get('sleep')==0)
    def observe(self,row,motion,now):
        if not row or row.get('uid')!=self.uid or row.get('online')!=1:
            self.reset();return False
        if row.get('sleep')==1:
            self.last=False;return False
        if not self.awake(row):self.reset();return False
        previous=self.last;self.last=bool(motion)
        if previous is False and motion and now-self.attempt>=120:
            self.attempt=now;return True
        return False

def channel_rows(rows):
    if not isinstance(rows,list) or len(rows)>64:raise ValueError('Invalid channel list')
    channels=set();uids=set()
    for row in rows:
        if not isinstance(row,dict):raise ValueError('Invalid channel')
        ch=row.get('channel');uid=row.get('uid','');online=row.get('online');sleep=row.get('sleep')
        if type(ch) is not int or not 0<=ch<64 or ch in channels:raise ValueError('Ambiguous channel')
        if type(online) is not int or online not in (0,1) or (online==1 and (type(sleep) is not int or sleep not in (0,1))):raise ValueError('Invalid channel state')
        if not isinstance(uid,str) or len(uid)>64 or (uid and uid in uids):raise ValueError('Ambiguous camera')
        channels.add(ch)
        if uid:uids.add(uid)
    return rows

def has_event(answer,channel=None):
    value=answer.get('value') if isinstance(answer,dict) else None
    if not isinstance(value,dict):raise ValueError('Unknown event state')
    if 'channel' in value and (type(value['channel']) is not int or value['channel']!=channel):raise ValueError('Wrong event channel')
    md=value.get('md');ai=value.get('ai',{})
    if not isinstance(md,dict) or type(md.get('alarm_state')) is not int or md['alarm_state'] not in (0,1) or not isinstance(ai,dict):raise ValueError('Unknown event state')
    states=[md['alarm_state']]
    for key,v in ai.items():
        if key not in ('people','vehicle','dog_cat','face','package'):continue
        if not isinstance(v,dict):raise ValueError('Unknown AI state')
        if v.get('support')==0:continue
        if type(v.get('alarm_state')) is not int or v['alarm_state'] not in (0,1):raise ValueError('Unknown AI state')
        states.append(v['alarm_state'])
    return any(states)

class Hub:
    """Only hub metadata and one explicit still capture. No streaming/settings API."""
    def __init__(self,host,pin,username,password):
        if not re.fullmatch(r'[a-zA-Z0-9.-]+',host) or not re.fullmatch(r'[0-9a-f]{64}',pin):raise ValueError('Invalid hub identity')
        self.host=host;self.pin=pin;self.username=username;self.password=password;self.token=None;self.lease=0
    def request(self,method,query,body=None,limit=MAX_IMAGE):
        ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT);ctx.check_hostname=False;ctx.verify_mode=ssl.CERT_NONE
        c=http.client.HTTPSConnection(self.host,443,context=ctx,timeout=8)
        try:
            c.connect()
            if not hmac.compare_digest(hashlib.sha256(c.sock.getpeercert(binary_form=True)).hexdigest(),self.pin):raise ValueError('Hub certificate changed')
            c.request(method,'/cgi-bin/api.cgi?'+urlencode(query),body,{'Content-Type':'application/json'})
            r=c.getresponse()
            if r.status!=200:raise ValueError('Hub unavailable')
            data=r.read(limit+1)
            if len(data)>limit:raise ValueError('Hub response too large')
            return data
        finally:c.close()
    def call(self,cmd,param):
        if cmd not in ('Login','Logout','GetChannelstatus','GetEvents'):raise ValueError('Command not allowed')
        query={'cmd':cmd}
        if self.token:query['token']=self.token
        data=json.loads(self.request('POST',query,json.dumps([{'cmd':cmd,'action':0,'param':param}])))
        if not isinstance(data,list) or not data or data[0].get('code')!=0:raise ValueError('Hub command refused')
        return data[0]
    def login(self):
        if self.token and time.monotonic()<self.lease:return
        if self.token:self.logout()
        result=self.call('Login',{'User':{'Version':'0','userName':self.username,'password':self.password}})
        self.token=result['value']['Token']['name'];self.lease=time.monotonic()+min(3000,result['value']['Token'].get('leaseTime',3600)-60)
    def logout(self):
        try:
            if self.token:self.call('Logout',{})
        finally:self.token=None;self.lease=0
    def channels(self):
        self.login();return self.call('GetChannelstatus',{})['value'].get('status',[])
    def events(self,channel):return has_event(self.call('GetEvents',{'channel':channel}),channel)
    def capture(self,channel):
        # Intentionally no retry: every caller has just rechecked UID/awake state.
        return self.request('GET',{'cmd':'Snap','channel':channel,'snapType':'sub','width':768,'height':432,'token':self.token})

def local_get(origin,path,limit=MAX_IMAGE):
    u=urlsplit(origin)
    if u.scheme!='http' or u.username or u.password or u.path not in ('','/') or u.query or u.fragment:raise ValueError('Invalid local origin')
    c=http.client.HTTPConnection(u.hostname,u.port,timeout=3)
    try:
        c.request('GET',path);r=c.getresponse()
        if r.status!=200:raise ValueError('Local source unavailable')
        data=r.read(limit+1)
        if len(data)>limit:raise ValueError('Local source too large')
        return data
    finally:c.close()

class Collector:
    def __init__(self,config,store,hub,clock=time.monotonic):
        self.config=config;self.store=store;self.hub=hub;self.stop=threading.Event();self.lock=threading.Lock()
        self.items=config['cameras'];self.states={c['id']:'waiting' for c in self.items};self.demand=-math.inf
        self.gates={c['id']:PassageGate(c['uid']) for c in self.items if c['mode']=='event'}
        self.clock=clock;self.cycleAt=clock()
        self.captureAttempts={key:0 for key in self.gates};self.batteryChecks=0
        # A restart cannot circumvent the battery capture cooldown.
        for gate in self.gates.values():gate.attempt=clock()
    def state(self,key,value):
        with self.lock:self.states[key]=value
    def feed(self):
        with self.lock:
            self.demand=time.monotonic();states=dict(self.states)
        now=int(time.time()*1000);items=[]
        for c in self.items:
            r=self.store.get(c['id']) or {'capturedAt':None,'revision':None}
            status=states[c['id']]
            if c['mode']=='live' and (not r['capturedAt'] or not 0<=now-r['capturedAt']<10000):status='offline'
            items.append({k:c[k] for k in ('id','label','mode')}|r|{'available':status in ('live','sleeping','waiting'),'status':status})
        return {'version':1,'updatedAt':now,'items':items}
    def battery_tick(self):
        self.batteryChecks+=1
        if not self.gates:return
        try:rows=channel_rows(self.hub.channels())
        except Exception:
            for key,g in self.gates.items():g.reset();self.state(key,'error')
            try:self.hub.logout()
            except Exception:pass
            return
        for c in self.items:
            if c['mode']!='event':continue
            key=c['id'];g=self.gates[key];row=next((r for r in rows if r.get('uid')==g.uid),None)
            if not g.awake(row):
                g.observe(row,False,self.clock());self.state(key,'sleeping' if row and row.get('online')==1 and row.get('sleep')==1 else 'offline');continue
            try:
                motion=self.hub.events(row['channel']);self.state(key,'waiting')
                if not g.observe(row,motion,self.clock()):continue
                # A camera may have fallen asleep between the event and this point.
                current=next((r for r in channel_rows(self.hub.channels()) if r.get('uid')==g.uid),None)
                if not g.awake(current) or current['channel']!=row['channel']:continue
                self.captureAttempts[key]+=1
                captured=int(time.time()*1000);data=self.hub.capture(row['channel'])
                self.store.put(key,data,captured)
                LOG.info('Saved passage image: %s',key)
            except Exception:
                g.reset();self.state(key,'error')
    def battery_loop(self):
        while not self.stop.is_set():
            try:self.battery_tick()
            except Exception:
                for key,g in self.gates.items():g.reset();self.state(key,'error')
                LOG.warning('Camera collection cycle failed')
            finally:self.cycleAt=self.clock()
            self.stop.wait(5)
    def live_image(self,key,data,captured_at,persist):
        # If Frigate repeats a frozen JPEG, its timestamp must not move forward.
        if self.store.image(key)!=data:self.store.put(key,data,captured_at,persist=persist)
    def live_loop(self):
        persisted=0
        while not self.stop.is_set():
            if time.monotonic()-self.demand<=10:
                for c in self.items:
                    if c['mode']!='live':continue
                    try:
                        stats=json.loads(local_get(self.config['frigate'],'/api/stats'))
                        fps=stats.get('cameras',{}).get(c['source'],{}).get('camera_fps',0)
                        if not isinstance(fps,(int,float)) or fps<=0:raise ValueError('No frames')
                        data=local_get(self.config['frigate'],'/api/'+c['source']+'/latest.jpg?height=432')
                        now=time.monotonic();save=now-persisted>=60
                        self.live_image(c['id'],data,int(time.time()*1000),persist=save)
                        if save:persisted=now
                        self.state(c['id'],'live')
                    except Exception:self.state(c['id'],'offline')
            self.stop.wait(1)
    def start(self):
        for fn in (self.battery_loop,self.live_loop):threading.Thread(target=fn,daemon=True).start()

def validate_config(c):
    items=c.get('cameras',[])
    if not isinstance(items,list) or not 1<=len(items)<=3:raise ValueError('Invalid camera count')
    ids=set();uids=set()
    for item in items:
        key=item.get('id','');mode=item.get('mode');label=item.get('label','')
        if not ID.fullmatch(key) or key in ids or mode not in ('live','event') or not isinstance(label,str) or not 1<=len(label)<=40:raise ValueError('Invalid camera')
        ids.add(key)
        if mode=='event':
            uid=item.get('uid','')
            if not re.fullmatch(r'[A-Za-z0-9]{8,64}',uid) or uid in uids:raise ValueError('Invalid camera identity')
            uids.add(uid)
        elif not re.fullmatch(r'[a-z][a-z0-9_-]{0,31}',item.get('source','')):raise ValueError('Invalid live source')
    if not c.get('allowedClients'):raise ValueError('Explicit clients required')
    return c

def handler(collector,allowed):
    ids={c['id'] for c in collector.items}
    class Handler(BaseHTTPRequestHandler):
        def log_message(self,*args):pass
        def do_GET(self):
            if self.client_address[0] not in allowed:self.send_error(403);return
            if self.path=='/cameras.json':
                body=json.dumps(collector.feed(),separators=(',',':')).encode();mime='application/json'
            elif self.path=='/health':
                if collector.clock()-collector.cycleAt>30:self.send_error(503);return
                body=json.dumps({'ok':True,'batteryChecks':collector.batteryChecks,'captureAttempts':dict(collector.captureAttempts)}).encode();mime='application/json'
            else:
                m=re.fullmatch(r'/images/([a-z][a-z0-9-]{0,23})\.jpg\?revision=([1-9][0-9]{0,15})',self.path)
                if not m or m[1] not in ids:self.send_error(404);return
                body=collector.store.image(m[1],int(m[2]));mime='image/jpeg'
                if body is None:self.send_error(409);return
            self.send_response(200);self.send_header('Content-Type',mime);self.send_header('Content-Length',str(len(body)));self.send_header('Cache-Control','no-store');self.send_header('X-Content-Type-Options','nosniff');self.end_headers()
            try:self.wfile.write(body)
            except (ConnectionError,OSError):pass
    return Handler

def main():
    parser=argparse.ArgumentParser();parser.add_argument('--config',required=True);parser.add_argument('--data',required=True);args=parser.parse_args()
    config=validate_config(json.loads(Path(args.config).read_text()))
    hub=None
    if any(c['mode']=='event' for c in config['cameras']):
        username=os.environ.pop('MOLI_CAMERA_USERNAME');password=os.environ.pop('MOLI_CAMERA_PASSWORD')
        hub=Hub(config['hubHost'],config['hubPin'],username,password)
    store=ImageStore(args.data);collector=Collector(config,store,hub)
    server=ThreadingHTTPServer((config['bind'],config.get('port',8794)),handler(collector,set(config['allowedClients'])))
    server.daemon_threads=True;collector.start();LOG.info('Camera cache started')
    try:server.serve_forever()
    finally:
        collector.stop.set();server.server_close()
        try:
            if hub:hub.logout()
        except Exception:pass

if __name__=='__main__':
    logging.basicConfig(level=logging.INFO,format='%(message)s')
    main()
