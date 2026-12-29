import pyarrow.parquet as pq, soundfile as sf, io
for i,b in enumerate(pq.ParquetFile('sdm.parquet').iter_batches(batch_size=1)):
    if i not in (1,2,4,5): continue
    r=b.to_pylist()[0]; a,sr=sf.read(io.BytesIO(r['audio']['bytes']),dtype='float32'); n=r['audio']['path'].split('.')[0]
    sf.write(n+'.wav',a[120*sr:720*sr],sr,subtype='PCM_16'); print(n)
