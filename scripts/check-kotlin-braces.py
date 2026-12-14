import re,sys
def strip_kt(s):
    out=[];i=0;n=len(s)
    while i<n:
        c=s[i]
        if c=='/' and i+1<n and s[i+1]=='/':
            while i<n and s[i]!='\n': i+=1
        elif c=='/' and i+1<n and s[i+1]=='*':
            i+=2
            while i+1<n and not (s[i]=='*' and s[i+1]=='/'): i+=1
            i+=2
        elif c=='"':
            if s[i:i+3]=='"""':
                i+=3
                while i+2<n and s[i:i+3]!='"""': i+=1
                i+=3
            else:
                i+=1
                while i<n:
                    if s[i]=='\\': i+=2; continue
                    if s[i]=='"': i+=1; break
                    i+=1
        elif c=="'":
            i+=1
            while i<n:
                if s[i]=='\\': i+=2; continue
                if s[i]=="'": i+=1; break
                i+=1
        else:
            out.append(c); i+=1
    return ''.join(out)

import os
bad=0
for p in sys.argv[1:]:
    # Deleted files appear in `git diff --name-only`; they have no braces to check.
    if not os.path.exists(p):
        print(f"--- {p.split('/')[-1]:28} (deleted)")
        continue
    t=strip_kt(open(p).read())
    b=t.count('{')-t.count('}'); pa=t.count('(')-t.count(')')
    flag = 'OK ' if (b==0 and pa==0) else 'BAD'
    if flag=='BAD': bad+=1
    print(f"{flag} {p.split('/')[-1]:28} braces={b} parens={pa}")
sys.exit(1 if bad else 0)
