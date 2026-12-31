# getmc.py FOLDER : Minecraft 26.4.1 from Mojang's own servers, in the shape horizon-prepare reads.
# Takes the exact version file that Horizon pins (research-lock.json, manifest_sha1); Mojang has republished it since.
import json,hashlib,os,sys,urllib.request,concurrent.futures as cf
R=sys.argv[1]
def get(url,path,sha):
    p=f'{R}/{path}'
    if os.path.exists(p) and hashlib.sha1(open(p,'rb').read()).hexdigest()==sha: return 0
    os.makedirs(os.path.dirname(p),exist_ok=True)
    for i in range(4):
        try:
            b=urllib.request.urlopen(url,timeout=60).read()
            assert hashlib.sha1(b).hexdigest()==sha,url
            open(p,'wb').write(b); return len(b)
        except Exception as e: err=e
    raise err
V='2e78ccd27d8b41f8450ba452a9d47689ee544578'
get(f'https://piston-meta.mojang.com/v1/packages/{V}/26.4.1.json','versions/26.4.1/26.4.1.json',V)
j=json.load(open(R+'/versions/26.4.1/26.4.1.json'))
d=j['downloads']; jobs=[(d['client']['url'],'versions/26.4.1/26.4.1.jar',d['client']['sha1']),(d['server']['url'],'server.jar',d['server']['sha1'])]
for l in j['libraries']:
    a=l['downloads'].get('artifact')
    if a: jobs.append((a['url'],'libraries/'+a['path'],a['sha1']))
i=j['assetIndex']; get(i['url'],f"assets/indexes/{i['id']}.json",i['sha1'])
for o in json.load(open(f"{R}/assets/indexes/{i['id']}.json"))['objects'].values():
    h=o['hash']; jobs.append((f'https://resources.download.minecraft.net/{h[:2]}/{h}',f'assets/objects/{h[:2]}/{h}',h))
jobs=list(dict.fromkeys(jobs)); print(len(jobs),'files')
with cf.ThreadPoolExecutor(24) as ex: print(sum(ex.map(lambda x:get(*x),jobs))/1e6,'MB ok')
