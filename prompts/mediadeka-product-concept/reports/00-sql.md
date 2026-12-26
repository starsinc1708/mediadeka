# SQL-проверка оркестратора

Windows, Python 3.13.14, чистая база 7a3ff03d в worktree 00. Ожидается откат до 75 после ошибки внутри 76 и повторное успешное обновление до 80 с гостевой записью, целой схемой и без нарушений FK. Схема загружена в память. SQL извлечён из MIGRATIONS, проставлены границы statement. Пустая медиатека, функция нормализации подставная. Не проверены Rust hooks бюджетов, vault, пользовательские записи, авария процесса и будущие миграции. Первые попытки требовали разрешить реэкспорты, разделители SQL и зарегистрировать UDF в стенде. Дефект продукта не выявлен.

```text
2026-12-26T09:16:42.367173+04:00 3.50.4
steps 80
PASS 75 tables 88
PASS 75 tables 88
PASS 80 tables 104
PASS guest preserved; elapsed ms 44.3
```

Для повтора передать этот блок в python -B - из корня изолированного дерева.

```python
from pathlib import Path
import sqlite3 as db, re, time, datetime
start=time.perf_counter()
print(datetime.datetime.now().astimezone().isoformat(), db.sqlite_version)
src=Path('app2/src')
def read(p): return p.read_text(encoding='utf8')
def get(mod,name):
    p=src/'storage'/f'{mod}.rs'
    if mod=='video': p=src/'video/schema.rs'
    if name=='CATALOG_BUDGET_MIGRATION': p=src/'storage/music/budget.rs'
    if name=='TAG_CACHE_BUDGET_MIGRATION': return get('playlists/imports/cache','BUDGET_MIGRATION')
    if name=='TAG_CACHE_MIGRATION': return get('playlists/imports/cache','MIGRATION')
    s=read(p)
    v=re.search(r'const '+name+r':\s*&str\s*=\s*',s)
    if not v:
        for f in (src/'storage'/mod).rglob('*.rs'):
            if 'const '+name+':' in read(f):return get(str(f.relative_to(src/'storage').with_suffix('')),name)
        raise AssertionError((mod,name))
    body=s[v.end():]
    if body.startswith('include_str!'):return read(p.parent/body.split('"')[1])
    assert body.startswith('"'),body[:80]
    return re.match(r'"((?:[^"\\]|\\.)*)"',body)[1].replace('\\"','"').replace('\\\n','')
m=read(src/'storage.rs').split('const MIGRATIONS: &[&[&str]] = &[')[1].split('\n];')[0]
steps=[]
for row in re.findall(r'&\[(.*?)\],',m,re.S):
    sql=''
    for literal,mod,name in re.findall(r'"([^"]*)"|(\w+)::(\w*MIGRATION)',row):
        sql+=(literal or get(mod,name))+';\n'
    assert sql.strip()
    steps.append(sql)
print('steps',len(steps))
con=db.connect(':memory:',isolation_level=None)
con.execute('pragma foreign_keys=ON')
con.create_function('mediadeka_search_normalize',1,lambda x:x,deterministic=True)
def run(a,b):
    con.executescript('BEGIN EXCLUSIVE;\n'+''.join(s+f'\nPRAGMA user_version={i};\n' for i,s in enumerate(steps[a:b],a+1))+'COMMIT;')
def check(v):
    assert con.execute('pragma user_version').fetchone()==(v,)
    assert con.execute('pragma integrity_check').fetchall()==[('ok',)]
    assert not con.execute('pragma foreign_key_check').fetchall()
    print('PASS',v,'tables',con.execute("select count(*) from sqlite_master where type='table'").fetchone()[0])
run(0,75)
check(75)
con.execute("insert or replace into startup(id,kind) values(1,'guest')")
try:con.executescript('BEGIN EXCLUSIVE;\n'+steps[75]+'\nPRAGMA user_version=76;\nSELECT * FROM injected_missing_table;')
except db.OperationalError as e:
    assert 'injected_missing_table' in str(e)
    con.rollback()
else: raise AssertionError
check(75)
run(75,len(steps))
check(len(steps))
assert con.execute("select kind from startup where id=1").fetchone()==('guest',)
print('PASS guest preserved; elapsed ms',round(1000*(time.perf_counter()-start),1))
```

## Запуск приложения

Ожидание — штатный CLI открывает версию 75, обновляет до 80 и сохраняет guest. Preview, импорт в новый профиль, повторный импорт и экспорт должны вернуть 0, integrity и FK остаются корректными. Факт совпал. Проверен штатный путь Store::open на имеющемся mediadeka.exe SHA-256 8AF1D2DA6107A924169A105C64EBB6A8B18F23652D52CB336F5040DB503A9E31. Пустой профиль не доказывает перенос коллекций.

```text
2026-12-26T09:18:04.431488+04:00 3.50.4
steps 80
PASS 75 tables 88
PASS 75 tables 88
export legacy 0 66.4 ms
PASS 80 tables 104
PASS guest
preview fresh 0 117.8 ms
import fresh 0 26.8 ms
import fresh 0 26.7 ms
export fresh 0 33.4 ms
PASS 80 tables 104
```

Повтор из .worktrees/concept26-00 с TEMP, TMP, CARGO_TARGET_DIR внутри него — заменить в предыдущем блоке участок начиная с run(75,len(steps)) на следующий.

```python
import subprocess,os,tempfile
exe=Path('../../app2/target/debug/mediadeka.exe').resolve()
base=Path(tempfile.mkdtemp(dir=Path.cwd()))
old=base/'legacy'
old.mkdir()
legacy=db.connect(old/'mediadeka.sqlite3')
con.backup(legacy)
legacy.close()
def cli(action,profile,backup):
    env=dict(os.environ,MEDIADEKA_PROFILE_DIR=str(profile),APPDATA=str(base),LOCALAPPDATA=str(base),USERPROFILE=str(base))
    t=time.perf_counter()
    p=subprocess.run([exe,'--profile-backup',action,base/backup,'--profile',profile],env=env,capture_output=True,timeout=12)
    print(action,profile.name,p.returncode,round(1000*(time.perf_counter()-t),1),'ms',p.stderr.decode(errors='replace')[:200])
    assert p.returncode==0
cli('export',old,'a.json')
con=db.connect(old/'mediadeka.sqlite3')
check(80)
assert con.execute("select kind from startup where id=1").fetchone()==('guest',)
print('PASS guest')
for action in ['preview','import','import']:cli(action,base/'fresh','a.json')
cli('export',base/'fresh','b.json')
con=db.connect(base/'fresh'/'mediadeka.sqlite3')
check(80)
```
