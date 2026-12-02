import os,sys
from pathlib import Path
# Preserve the collector/SSH if global memory is exhausted; no RAM limit imposed.
Path('/proc/self/oom_score_adj').write_text('500')
os.execvp(sys.argv[1],sys.argv[1:])
