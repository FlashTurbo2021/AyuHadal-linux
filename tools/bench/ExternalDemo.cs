// External forced-render comparison across the immutable Build18, Build19
// and candidate --bench hidden demo. This NEVER starts a real profile,
// changes the input desktop, or captures the user's screen. It addresses
// only HWNDs owned by the exact process on our own newly created desktop.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace HadalBench {
 public sealed class ExternalDemoResult {
  public string Metric="synchronous synthetic input + forced PrintWindow client render into private memory DIB; not native input-to-paint or DWM FPS";
  public int RequestedWidth,RequestedHeight,Dpi,ClientWidth,ClientHeight;
  public string EditorClass;
  public int RowsInjected;
  public int ScrollChangedFrames;
  public double ColdHistoryStabilizeMs;
  public bool ReturnedToOrigin;
  public int PickerChangedFrames;
  public int ShortInputUnits,LongInputUnits;
  public bool Completed,DeepValid,ComposerValid,PickerValid;
  public string Failure,PickerFailure;
  public List<double> DeepScrollMs=new List<double>();
  public List<double> ShortComposerMs=new List<double>();
  public List<double> LongComposerMs=new List<double>();
  public List<double> PickerScrollMs=new List<double>();
  public RunResult Resource;
 }
 internal static class ExternalDemo {
  const uint SMTO=0x23,WM_SETTEXT=0x000c,WM_GETTEXT=0x000d,WM_GETTEXTLENGTH=0x000e,WM_KEYDOWN=0x0100,WM_CHAR=0x0102,WM_MOUSEWHEEL=0x020a,WM_LBUTTONDOWN=0x0201,WM_LBUTTONUP=0x0202,EM_SETSEL=0x00b1,EM_REPLACESEL=0x00c2;
  const uint WS_VISIBLE=0x10000000;
  const uint SENTINEL=0x00aa55aa;
  [StructLayout(LayoutKind.Sequential)] struct RECT {public int left,top,right,bottom;public int Width{get{return right-left;}}public int Height{get{return bottom-top;}}}
  [StructLayout(LayoutKind.Sequential)] struct POINT{public int x,y;}
  [StructLayout(LayoutKind.Sequential)] struct BITMAPINFOHEADER{public uint size;public int width,height;public ushort planes,bits;public uint compression,image,xppm,yppm,colors,important;}
  [StructLayout(LayoutKind.Sequential)] struct BITMAPINFO{public BITMAPINFOHEADER header;public uint color;}
  delegate bool EnumProc(IntPtr hwnd,IntPtr data);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  [DllImport("user32.dll",SetLastError=true)] static extern bool SetThreadDesktop(IntPtr desktop);
  [DllImport("user32.dll",SetLastError=true)] static extern IntPtr GetThreadDesktop(uint thread);
  [DllImport("user32.dll",SetLastError=true)] static extern bool EnumDesktopWindows(IntPtr desktop,EnumProc proc,IntPtr data);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
  [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)] static extern int GetClassNameW(IntPtr hwnd,StringBuilder b,int n);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hwnd);
  [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd,out RECT r);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd,out RECT r);
  [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)] static extern IntPtr GetWindowLongPtrW(IntPtr hwnd,int index);
  [DllImport("user32.dll",SetLastError=true)] static extern bool AdjustWindowRectExForDpi(ref RECT r,uint style,bool menu,uint exStyle,uint dpi);
  [DllImport("user32.dll",SetLastError=true)] static extern bool SetWindowPos(IntPtr hwnd,IntPtr after,int x,int y,int cx,int cy,uint flags);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd,ref POINT p);
  [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr hwnd,ref POINT p);
  [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern bool PostMessageW(IntPtr hwnd,uint msg,UIntPtr wp,IntPtr lp);
  [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern IntPtr SendMessageTimeoutW(IntPtr hwnd,uint msg,UIntPtr wp,IntPtr lp,uint flags,uint timeout,out UIntPtr result);
  [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern IntPtr SendText(IntPtr hwnd,uint msg,UIntPtr wp,string lp,uint flags,uint timeout,out UIntPtr result);
  [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern IntPtr ReadText(IntPtr hwnd,uint msg,UIntPtr wp,StringBuilder lp,uint flags,uint timeout,out UIntPtr result);
  [DllImport("user32.dll",SetLastError=true)] static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
  [DllImport("gdi32.dll",SetLastError=true)] static extern IntPtr CreateCompatibleDC(IntPtr dc);
  [DllImport("gdi32.dll",SetLastError=true)] static extern bool DeleteDC(IntPtr dc);
  [DllImport("gdi32.dll",SetLastError=true)] static extern IntPtr CreateDIBSection(IntPtr dc,ref BITMAPINFO info,uint usage,out IntPtr bits,IntPtr section,uint offset);
  [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc,IntPtr obj);
  [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr obj);
  [DllImport("gdi32.dll")] static extern bool GdiFlush();

  static Exception Fail(string reason){return new InvalidOperationException(reason+" (Win32 "+Marshal.GetLastWin32Error()+")");}
  static string Class(IntPtr h){StringBuilder b=new StringBuilder(64);GetClassNameW(h,b,b.Capacity);return b.ToString();}
  static UIntPtr Send(IntPtr h,uint msg,UIntPtr wp,IntPtr lp){
   UIntPtr result;if(SendMessageTimeoutW(h,msg,wp,lp,SMTO,3000,out result)==IntPtr.Zero)throw Fail("Synthetic message 0x"+msg.ToString("x")+" timed out/failed");return result;
  }
  static void Text(IntPtr editor,string s,uint msg=WM_SETTEXT){
   UIntPtr result;if(SendText(editor,msg,msg==EM_REPLACESEL?(UIntPtr)1:UIntPtr.Zero,s,SMTO,3000,out result)==IntPtr.Zero)throw Fail("Synthetic text change failed");
  }
  static string GetText(IntPtr h){
   ulong n=Send(h,WM_GETTEXTLENGTH,UIntPtr.Zero,IntPtr.Zero).ToUInt64();if(n>65000)throw new InvalidOperationException("Unexpected demo text length");
   StringBuilder b=new StringBuilder((int)n+2);UIntPtr result;if(ReadText(h,WM_GETTEXT,(UIntPtr)(uint)b.Capacity,b,SMTO,3000,out result)==IntPtr.Zero)throw Fail("Synthetic text verification failed");return b.ToString();
  }
  static void Wait(Func<bool> condition,int ms,string failure){
   Stopwatch watch=Stopwatch.StartNew();while(watch.ElapsedMilliseconds<ms){if(condition())return;Thread.Sleep(10);}throw new InvalidOperationException(failure);
  }
  static void Own(IntPtr h,uint pid){uint actual;GetWindowThreadProcessId(h,out actual);if(h==IntPtr.Zero||actual!=pid)throw new InvalidOperationException("Window is not owned by exact benchmark PID");}
  static IntPtr Find(IntPtr d,uint pid){
   IntPtr found=IntPtr.Zero;Wait(delegate{
    EnumDesktopWindows(d,delegate(IntPtr w,IntPtr _){uint who;GetWindowThreadProcessId(w,out who);if(who==pid&&Class(w)=="HadalNative"){found=w;return false;}return true;},IntPtr.Zero);
    return found!=IntPtr.Zero;
   },8000,"No Hadal demo window on the private desktop");return found;
  }
  static int Scale(int n,int dpi){return (n*dpi+48)/96;}
  static IntPtr Pack(int x,int y){if(x<short.MinValue||x>short.MaxValue||y<short.MinValue||y>short.MaxValue)throw new InvalidOperationException("Coordinates outside Win32 signed 16-bit event range");return new IntPtr((long)((ushort)x|((uint)(ushort)y<<16)));}
  static void Click(IntPtr hwnd,int x,int y){
   Send(hwnd,WM_LBUTTONDOWN,(UIntPtr)1,Pack(x,y));Send(hwnd,WM_LBUTTONUP,UIntPtr.Zero,Pack(x,y));
  }
  static void Wheel(IntPtr hwnd,int x,int y,int delta){
   POINT p=new POINT{x=x,y=y};if(!ClientToScreen(hwnd,ref p))throw Fail("ClientToScreen");
   Send(hwnd,WM_MOUSEWHEEL,(UIntPtr)((uint)(ushort)delta<<16),Pack(p.x,p.y));
  }
  sealed class Surface:IDisposable{
   readonly IntPtr dc,bmp,bits,old;
   readonly int w,h;
   readonly int[] clear,buffer;
   public Surface(int width,int height){
    if(width<1||height<1||(long)width*height>16000000)throw new ArgumentException("Benchmark DIB dimensions out of range");
    w=width;h=height;clear=new int[w*h];buffer=new int[w*h];for(int i=0;i<clear.Length;i++)clear[i]=(int)SENTINEL;
    dc=CreateCompatibleDC(IntPtr.Zero);if(dc==IntPtr.Zero)throw Fail("CreateCompatibleDC");
    BITMAPINFO info=new BITMAPINFO();info.header.size=(uint)Marshal.SizeOf(typeof(BITMAPINFOHEADER));info.header.width=w;info.header.height=-h;info.header.planes=1;info.header.bits=32;info.header.image=(uint)(w*h*4);
    bmp=CreateDIBSection(dc,ref info,0,out bits,IntPtr.Zero,0);
    if(bmp==IntPtr.Zero||bits==IntPtr.Zero){if(bmp!=IntPtr.Zero)DeleteObject(bmp);DeleteDC(dc);throw Fail("CreateDIBSection");}
    old=SelectObject(dc,bmp);if(old==IntPtr.Zero||old==new IntPtr(-1)){DeleteObject(bmp);DeleteDC(dc);throw Fail("SelectObject");}
   }
   public void Prepare(){Marshal.Copy(clear,0,bits,clear.Length);}
   public void Render(IntPtr hwnd){
    // PrintWindow requests the *target app* to draw its client into our
    // memory DC; no screen DC, desktop pixels or unrelated HWND.
    if(!PrintWindow(hwnd,dc,1)||!GdiFlush())throw Fail("Private demo PrintWindow");
   }
   public ulong Hash(int l,int t,int r,int b){
    Marshal.Copy(bits,buffer,0,buffer.Length);l=Math.Max(0,l);t=Math.Max(0,t);r=Math.Min(w,r);b=Math.Min(h,b);
    ulong hash=14695981039346656037UL;int count=0,painted=0;
    for(int y=t;y<b;y+=5)for(int x=l;x<r;x+=5){
     uint pixel=(uint)buffer[y*w+x]&0xffffff;count++;
     if(pixel!=SENTINEL)painted++;
     hash=unchecked((hash^pixel)*1099511628211UL);
    }
    if(count==0||painted<count*9/10)throw new InvalidOperationException("Private render missing/blank (sentinel not overwritten)");
    return hash;
   }
   public void Dispose(){SelectObject(dc,old);DeleteObject(bmp);DeleteDC(dc);}
  }
  static double InputRender(Surface surface,IntPtr hwnd,Action input){
   surface.Prepare();Stopwatch watch=Stopwatch.StartNew();input();surface.Render(hwnd);watch.Stop();return watch.Elapsed.TotalMilliseconds;
  }
  static ulong StableHistory(Surface surface,IntPtr hwnd,int l,int t,int right,int bottom){
   ulong previous=0;int stable=0;Stopwatch watch=Stopwatch.StartNew();
   while(watch.ElapsedMilliseconds<1800){
    surface.Prepare();surface.Render(hwnd);ulong now=surface.Hash(l,t,right,bottom);
    if(now==previous){stable++;if(stable>=2)return now;}else{stable=0;previous=now;}
    Thread.Sleep(10);
   }
   throw new InvalidOperationException("Hidden synthetic history render did not stabilize; no comparable deep-scroll metric");
  }
  static string Payload(int i){string body="O02 synthetic #"+i.ToString("D3",System.Globalization.CultureInfo.InvariantCulture)+" • русский English 😀";
   if(i%9==0){StringBuilder b=new StringBuilder(body);for(int j=0;j<20;j++)b.Append(" русский текст English 😀 ссылка https://example.org/ ");body=b.ToString();}
   return body;
  }
  static string Draft(int target){string row="Русский English 😀 https://example.org/ 👩‍💻 ";
   StringBuilder b=new StringBuilder(target+row.Length);while(b.Length<target)b.Append(row);return b.ToString();}
  static void Composer(Surface render,IntPtr hwnd,IntPtr editor,string draft,List<double> times){
   Text(editor,draft);Wait(delegate{return GetText(editor)==draft;},2000,"Long/short demo draft did not round-trip");
   Thread.Sleep(40);RECT cr;if(!GetClientRect(editor,out cr)||cr.Width<=0||cr.Height<=0)throw Fail("Native editor geometry unavailable");
   using(var editorSurface=new Surface(cr.Width,cr.Height)){
    for(int i=0;i<40;i++){
     int at=draft.Length;Send(editor,EM_SETSEL,(UIntPtr)(uint)at,new IntPtr(at));
     render.Prepare();editorSurface.Prepare();Stopwatch watch=Stopwatch.StartNew();
     Send(editor,WM_CHAR,(UIntPtr)(uint)'x',new IntPtr(1));render.Render(hwnd);editorSurface.Render(editor);watch.Stop();
     editorSurface.Hash(0,0,cr.Width,cr.Height);times.Add(watch.Elapsed.TotalMilliseconds);
     if(GetText(editor)!=draft+"x")throw new InvalidOperationException("Synthetic input verification failed");
     Send(editor,EM_SETSEL,(UIntPtr)(uint)at,new IntPtr(at+1));Text(editor,"",EM_REPLACESEL);
     if(GetText(editor)!=draft)throw new InvalidOperationException("Synthetic undo pair changed original draft");
    }
   }
   Text(editor,"");
  }
  public static void Drive(IntPtr desktop,uint pid,ExternalDemoResult r){
   IntPtr prior=GetThreadDesktop(GetCurrentThreadId());
   if(!SetThreadDesktop(desktop)){r.Failure="SetThreadDesktop(private) failed";return;}
   try{
    IntPtr hwnd=Find(desktop,pid);Own(hwnd,pid);IntPtr editor=GetDlgItem(hwnd,102);Own(editor,pid);
    r.EditorClass=Class(editor);if(!r.EditorClass.StartsWith("RICHEDIT",StringComparison.OrdinalIgnoreCase))throw new InvalidOperationException("Common workload requires the same native RichEdit control");
    if(IsWindowVisible(hwnd))throw new InvalidOperationException("--bench did not remain hidden");
    r.Dpi=(int)GetDpiForWindow(hwnd);if(r.Dpi<96)throw new InvalidOperationException("DPI unavailable");
    RECT desired=new RECT{right=Scale(r.RequestedWidth,r.Dpi),bottom=Scale(r.RequestedHeight,r.Dpi)};
    if(!AdjustWindowRectExForDpi(ref desired,(uint)GetWindowLongPtrW(hwnd,-16).ToInt64(),false,(uint)GetWindowLongPtrW(hwnd,-20).ToInt64(),(uint)r.Dpi)
       ||!SetWindowPos(hwnd,IntPtr.Zero,0,0,desired.Width,desired.Height,0x0002|0x0004|0x0010))throw Fail("Private demo resize");
    RECT actual;GetClientRect(hwnd,out actual);r.ClientWidth=actual.Width;r.ClientHeight=actual.Height;
    if(r.ClientWidth!=Scale(r.RequestedWidth,r.Dpi)||r.ClientHeight!=Scale(r.RequestedHeight,r.Dpi))throw new InvalidOperationException("Requested logical client geometry not attained");
    using(var render=new Surface(r.ClientWidth,r.ClientHeight)){
     render.Prepare();render.Render(hwnd);render.Hash(0,0,r.ClientWidth,r.ClientHeight);
     // Published demo MAX_LOCAL is 100; sending 100 harmless local rows
     // replaces the initial eight demo rows. --bench never opens TDLib.
     for(int i=1;i<=100;i++){
      if(IsWindowVisible(hwnd))throw new InvalidOperationException("Demo window unexpectedly shown");
      string text=Payload(i);Text(editor,text);if(GetText(editor)!=text)throw new InvalidOperationException("Demo fixture text mismatch");
      if(!PostMessageW(editor,WM_KEYDOWN,(UIntPtr)0x0d,new IntPtr(1)))throw Fail("Queue local demo submission");
      Wait(delegate{return GetText(editor).Length==0;},2000,"Local demo submission not confirmed; refusing further fixture actions");r.RowsInjected++;
     }
     int pointX=r.ClientWidth-Scale(190,r.Dpi),pointY=Scale(HEAD_BASE+130,r.Dpi);
     int histL=Scale(420,r.Dpi),histT=Scale(110,r.Dpi),histBottom=r.ClientHeight-Scale(90,r.Dpi);
     Stopwatch cold=Stopwatch.StartNew();ulong previous=StableHistory(render,hwnd,histL,histT,r.ClientWidth-Scale(16,r.Dpi),histBottom),origin=previous;cold.Stop();r.ColdHistoryStabilizeMs=cold.Elapsed.TotalMilliseconds;
     for(int i=0;i<48;i++){
      int delta=i<24?120:-120;
      r.DeepScrollMs.Add(InputRender(render,hwnd,delegate{Wheel(hwnd,pointX,pointY,delta);}));
      ulong next=render.Hash(histL,histT,r.ClientWidth-Scale(16,r.Dpi),histBottom);
      if(next!=previous)r.ScrollChangedFrames++;previous=next;
     }
     // Deep scroll really must change rendered content, not merely send wheel.
     r.ReturnedToOrigin=StableHistory(render,hwnd,histL,histT,r.ClientWidth-Scale(16,r.Dpi),histBottom)==origin;
     if(r.ScrollChangedFrames<20||!r.ReturnedToOrigin)throw new InvalidOperationException("Deep scroll did not move enough rendered history frames");
     r.DeepValid=true;
     string shortDraft="O02 короткий черновик 😀";string longDraft=Draft(10000);r.ShortInputUnits=shortDraft.Length;r.LongInputUnits=longDraft.Length;
     Composer(render,hwnd,editor,shortDraft,r.ShortComposerMs);Composer(render,hwnd,editor,longDraft,r.LongComposerMs);r.ComposerValid=true;
     // Static native emoji picker, confirm its exact own search child exists
     // and actual rendering changes on wheel; no custom/network sticker fetch.
     try{
      Click(hwnd,r.ClientWidth-Scale(64,r.Dpi),r.ClientHeight-Scale(26,r.Dpi));
      IntPtr search=IntPtr.Zero;Wait(delegate{search=GetDlgItem(hwnd,105);return search!=IntPtr.Zero&&((uint)GetWindowLongPtrW(search,-16).ToInt64()&WS_VISIBLE)!=0;},1500,"Emoji picker search control did not open");
      Own(search,pid);RECT sr;GetWindowRect(search,out sr);POINT p=new POINT{x=(sr.left+sr.right)/2,y=sr.bottom+Scale(75,r.Dpi)};
      if(!ScreenToClient(hwnd,ref p))throw Fail("Picker coordinates");
      render.Prepare();render.Render(hwnd);ulong last=render.Hash(r.ClientWidth-Scale(355,r.Dpi),Math.Max(0,p.y-Scale(40,r.Dpi)),r.ClientWidth-2,r.ClientHeight-Scale(60,r.Dpi));
      for(int i=0;i<24;i++){
       int delta=i<12?-120:120;r.PickerScrollMs.Add(InputRender(render,hwnd,delegate{Wheel(hwnd,p.x,p.y,delta);}));
       ulong next=render.Hash(r.ClientWidth-Scale(355,r.Dpi),Math.Max(0,p.y-Scale(40,r.Dpi)),r.ClientWidth-2,r.ClientHeight-Scale(60,r.Dpi));
       if(next!=last)r.PickerChangedFrames++;last=next;
      }
      r.PickerValid=r.PickerChangedFrames>=8;
      if(!r.PickerValid)r.PickerFailure="Picker scroll did not move enough rendered frames";
     }catch(Exception e){r.PickerFailure=e.Message;}
    }
    r.Completed=r.DeepValid&&r.ComposerValid;
   }catch(Exception e){r.Failure=e.Message;r.Completed=false;}
   finally{if(prior!=IntPtr.Zero)SetThreadDesktop(prior);}
  }
  const int HEAD_BASE=74;
 }
}
