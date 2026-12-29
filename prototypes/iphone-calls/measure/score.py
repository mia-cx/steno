import json,glob,re,sys,xml.etree.ElementTree as ET
from collections import defaultdict
import meeteval
from whisper_normalizer.english import EnglishTextNormalizer
norm=EnglishTextNormalizer(); tot=defaultdict(int)
for f in sorted(glob.glob('*.out.json')):
    m=f.split('.')[0]; ref={}
    for x in glob.glob(f'ann/words/{m}.*.words.xml'):
        w=[e.text for e in ET.parse(x).getroot() if e.tag=='w' and e.get('punc')!='true' and e.get('starttime') and 120<=float(e.get('starttime'))<720]
        ref[x.split('.')[1]]=norm(' '.join(w))
    hyp=defaultdict(str); t=json.load(open(f))
    for l in t['lines']: hyp[l['speaker']]+=' '+l['text']
    hyp={str(k):norm(v) for k,v in hyp.items()}
    cp=meeteval.wer.cp_word_error_rate(ref,hyp)
    n=sum(len(v.split()) for v in ref.values())
    print(m,'words',n,'heard',sum(len(v.split()) for v in hyp.values()),'speakers heard',len(hyp),{k:len(v.split()) for k,v in hyp.items()},f'cpWER {100*cp.error_rate:.1f}% (missed {cp.deletions}, extra {cp.insertions}, wrong {cp.substitutions})')
    tot['e']+=cp.errors; tot['n']+=cp.length
print('all',f"{100*tot['e']/tot['n']:.1f}%")
