// A deliberately isolated native launcher for immutable Hadal --ui-bench
// executables. No SwitchDesktop, SendInput, desktop capture or foreground
// window enumeration. The test may show its window on its own inactive
// desktop; it is never made visible on the user's input desktop.
using System;
using System.Collections;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace HadalBench {
 public sealed class JobMemorySample { public double ElapsedMs; public uint Count; public bool Complete; public ulong PrivateBytes; public ulong MainPrivateBytes; }
 public sealed class RunResult {
  public uint ProcessId;
  public uint ExitCode;
  public bool TimedOut;
  public bool ControlledStopAfterWorkload;
  public bool InputDesktopUnchanged;
  public double ElapsedMs;
  public double? CpuMs;
  public ulong? PeakWorkingSetBytes;
  public ulong? PeakPrivateBytesSampled;
  public ulong? ReadBytes;
  public ulong? WriteBytes;
  public int PeakGdiObjects;
  public int PeakUserObjects;
  public int Samples;
  public ulong? PeakJobPrivateBytesSampled;public List<JobMemorySample> JobMemory;public int PeakJobProcesses;

 }
 public static class PrivateDesktop {
  const uint READOBJECTS=0x0001, CREATEWINDOW=0x0002, CREATEMENU=0x0004, ENUMERATE=0x0040, WRITEOBJECTS=0x0080;
  const uint CREATE_SUSPENDED=0x4, CREATE_UNICODE_ENVIRONMENT=0x400, KILL_ON_JOB_CLOSE=0x2000;
  const uint WAIT_OBJECT_0=0, WAIT_TIMEOUT=258, WAIT_FAILED=0xffffffff;

  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct STARTUPINFO {
   public uint cb;
   public string lpReserved,lpDesktop,lpTitle;
   public uint dwX,dwY,dwXSize,dwYSize,dwXCountChars,dwYCountChars,dwFillAttribute,dwFlags;
   public ushort wShowWindow,cbReserved2;
   public IntPtr lpReserved2,hStdInput,hStdOutput,hStdError;
  }
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct STARTUPINFOEX { public STARTUPINFO StartupInfo; public IntPtr lpAttributeList; }
  [StructLayout(LayoutKind.Sequential)] struct SECURITY_ATTRIBUTES { public uint nLength;public IntPtr lpSecurityDescriptor;[MarshalAs(UnmanagedType.Bool)]public bool bInheritHandle; }
  [StructLayout(LayoutKind.Sequential)] struct PROCESS_INFORMATION { public IntPtr hProcess,hThread; public uint dwProcessId,dwThreadId; }
  [StructLayout(LayoutKind.Sequential)] struct BASIC_LIMIT {
   public long PerProcessUserTimeLimit,PerJobUserTimeLimit;
   public uint LimitFlags;
   public UIntPtr MinimumWorkingSetSize,MaximumWorkingSetSize;
   public uint ActiveProcessLimit;
   public UIntPtr Affinity;
   public uint PriorityClass,SchedulingClass;
  }
  [StructLayout(LayoutKind.Sequential)] struct IO_COUNTERS {
   public ulong ReadOperationCount,WriteOperationCount,OtherOperationCount,ReadTransferCount,WriteTransferCount,OtherTransferCount;
  }
  [StructLayout(LayoutKind.Sequential)] struct EXTENDED_LIMIT {
   public BASIC_LIMIT BasicLimitInformation;
   public IO_COUNTERS IoInfo;
   public UIntPtr ProcessMemoryLimit,JobMemoryLimit,PeakProcessMemoryUsed,PeakJobMemoryUsed;
  }
  [StructLayout(LayoutKind.Sequential)] struct MEM {
   public uint cb,PageFaultCount;
   public UIntPtr PeakWorkingSetSize,WorkingSetSize,QuotaPeakPagedPoolUsage,QuotaPagedPoolUsage,QuotaPeakNonPagedPoolUsage,QuotaNonPagedPoolUsage,PagefileUsage,PeakPagefileUsage,PrivateUsage;
  }
  [StructLayout(LayoutKind.Sequential)] struct FILETIME { public uint lo,hi; }

  [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern IntPtr CreateDesktopW(string name,IntPtr device,IntPtr mode,uint flags,uint access,IntPtr attributes);
  [DllImport("user32.dll",SetLastError=true)] static extern bool CloseDesktop(IntPtr desktop);
  [DllImport("user32.dll",SetLastError=true)] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
  [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern bool GetUserObjectInformationW(IntPtr handle,int index,StringBuilder buffer,uint size,out uint needed);
  [DllImport("user32.dll",SetLastError=true)] static extern uint GetGuiResources(IntPtr process,uint flags);
  [DllImport("kernel32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)]
  static extern bool CreateProcessW(string application,StringBuilder command,IntPtr processAttributes,IntPtr threadAttributes,bool inherit,uint flags,IntPtr environment,string currentDirectory,ref STARTUPINFO startup,out PROCESS_INFORMATION pi);
  [DllImport("kernel32.dll",EntryPoint="CreateProcessW",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)]
  static extern bool CreateProcessEx(string application,StringBuilder command,IntPtr processAttributes,IntPtr threadAttributes,bool inherit,uint flags,IntPtr environment,string currentDirectory,ref STARTUPINFOEX startup,out PROCESS_INFORMATION pi);
  [DllImport("kernel32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)]
  static extern IntPtr CreateFileW(string path,uint access,uint share,ref SECURITY_ATTRIBUTES attrs,uint disposition,uint flags,IntPtr template);
  [DllImport("kernel32.dll",SetLastError=true)]static extern bool InitializeProcThreadAttributeList(IntPtr attributes,uint count,uint flags,ref UIntPtr bytes);
  [DllImport("kernel32.dll",SetLastError=true)]static extern bool UpdateProcThreadAttribute(IntPtr list,uint flags,UIntPtr attribute,IntPtr value,UIntPtr size,IntPtr previous,IntPtr returned);
  [DllImport("kernel32.dll")]static extern void DeleteProcThreadAttributeList(IntPtr list);
  [DllImport("kernel32.dll",CharSet=CharSet.Unicode,ExactSpelling=true,SetLastError=true)] static extern IntPtr CreateJobObjectW(IntPtr attributes,string name);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetInformationJobObject(IntPtr job,int clazz,ref EXTENDED_LIMIT limits,uint bytes);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool AssignProcessToJobObject(IntPtr job,IntPtr process);
  [DllImport("kernel32.dll",SetLastError=true)]static extern bool QueryInformationJobObject(IntPtr job,int clazz,IntPtr info,uint bytes,out uint returned);
  [DllImport("kernel32.dll",SetLastError=true)]static extern IntPtr OpenProcess(uint access,bool inherit,uint pid);
  [DllImport("kernel32.dll",SetLastError=true)]static extern bool IsProcessInJob(IntPtr process,IntPtr job,out bool member);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool TerminateJobObject(IntPtr job,uint code);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool TerminateProcess(IntPtr process,uint code);
  [DllImport("kernel32.dll",SetLastError=true)] static extern uint ResumeThread(IntPtr thread);
  [DllImport("kernel32.dll",SetLastError=true)] static extern uint WaitForSingleObject(IntPtr handle,uint ms);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetExitCodeProcess(IntPtr process,out uint code);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetProcessTimes(IntPtr process,out FILETIME created,out FILETIME exited,out FILETIME kernel,out FILETIME user);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetProcessIoCounters(IntPtr process,out IO_COUNTERS counters);
  [DllImport("psapi.dll",SetLastError=true)] static extern bool GetProcessMemoryInfo(IntPtr process,ref MEM mem,uint bytes);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool CloseHandle(IntPtr handle);

  static Exception Error(string op){return new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(),op);}
  static string Name(IntPtr d){
   StringBuilder b=new StringBuilder(512);uint needed;
   if(!GetUserObjectInformationW(d,2,b,(uint)(b.Capacity*2),out needed)) throw Error("GetUserObjectInformationW(UOI_NAME)");
   return b.ToString();
  }
  static string InputName(){
   IntPtr d=OpenInputDesktop(0,false,READOBJECTS);
   if(d==IntPtr.Zero) throw Error("No accessible input desktop (locked session or non-interactive host); no benchmark started");
   try{return Name(d);}finally{CloseDesktop(d);}
  }
  // Standard Windows argv quoting, including a trailing backslash in a path.
  static string Quote(string s){
   if(s==null)throw new ArgumentNullException("s");
   StringBuilder b=new StringBuilder("\"");int slashes=0;
   foreach(char c in s){
    if(c=='\\'){slashes++;continue;}
    if(c=='"'){b.Append('\\',slashes*2+1);b.Append('"');}
    else{b.Append('\\',slashes);b.Append(c);}
    slashes=0;
   }
   b.Append('\\',slashes*2);b.Append('"');return b.ToString();
  }
  static string EnvironmentBlock(string root,string cwd,bool tests){
   // No inherited account/token/secret variables. File paths point into the
   // fresh test root. Actual OS credential stores are not opened by --ui-bench.
   var env=new SortedDictionary<string,string>(StringComparer.OrdinalIgnoreCase);
   foreach(string key in new[]{"SystemRoot","windir","SystemDrive","ComSpec","ProgramFiles","ProgramFiles(x86)","ProgramW6432","ProgramData","CommonProgramFiles","CommonProgramFiles(x86)","NUMBER_OF_PROCESSORS","PROCESSOR_ARCHITECTURE","PROCESSOR_IDENTIFIER"}){
    string v=Environment.GetEnvironmentVariable(key);if(!String.IsNullOrEmpty(v))env[key]=v;
   }
   string system=Environment.GetEnvironmentVariable("SystemRoot");
   if(String.IsNullOrEmpty(system))throw new InvalidOperationException("SystemRoot missing");
   env["PATH"]=cwd+";"+Path.Combine(system,"System32")+";"+system;
   foreach(string key in new[]{"LOCALAPPDATA","APPDATA","TEMP","TMP","USERPROFILE"}){
    string path=Path.Combine(root,key);Directory.CreateDirectory(path);env[key]=path;
   }
   env["HOMEDRIVE"]=Path.GetPathRoot(root).TrimEnd('\\');
   env["HOMEPATH"]=env["USERPROFILE"].Substring(env["HOMEDRIVE"].Length);
   if(tests){env["HADAL_TEST_DIR"]=Path.Combine(root,"fixture");env["RUST_BACKTRACE"]="1";env["RUST_TEST_THREADS"]="1";}
   StringBuilder b=new StringBuilder();
   foreach(var kv in env)b.Append(kv.Key).Append('=').Append(kv.Value).Append('\0');
   return b.Append('\0').ToString();
  }
  static double Millis(FILETIME n){return (((ulong)n.hi<<32)|n.lo)/10000.0;}
  static ulong Max(ulong? a,ulong b){return Math.Max(a.GetValueOrDefault(),b);}
  static void Sample(IntPtr process,RunResult r){
   MEM m=new MEM();m.cb=(uint)Marshal.SizeOf(typeof(MEM));
   if(GetProcessMemoryInfo(process,ref m,m.cb)){
    r.PeakWorkingSetBytes=Max(r.PeakWorkingSetBytes,m.PeakWorkingSetSize.ToUInt64());
    r.PeakPrivateBytesSampled=Max(r.PeakPrivateBytesSampled,m.PrivateUsage.ToUInt64());r.Samples++;
   }
   r.PeakGdiObjects=Math.Max(r.PeakGdiObjects,(int)GetGuiResources(process,0));
   r.PeakUserObjects=Math.Max(r.PeakUserObjects,(int)GetGuiResources(process,1));
  }
  static void SampleJob(IntPtr job,RunResult r,double elapsed){
   // Only the harness-owned kill-on-close job may be sampled. Verify current
   // job membership before reading counters so a recycled PID is not read.
   const int capacity=64;int bytes=8+capacity*IntPtr.Size;IntPtr data=Marshal.AllocHGlobal(bytes);
   try{uint returned;JobMemorySample sample=new JobMemorySample{ElapsedMs=elapsed,Complete=true};
    if(!QueryInformationJobObject(job,3,data,(uint)bytes,out returned)){sample.Complete=false;r.JobMemory.Add(sample);return;}
    uint count=(uint)Marshal.ReadInt32(data,4);sample.Count=count;
    if(count==0||count>capacity){sample.Complete=false;r.JobMemory.Add(sample);return;}
    for(int i=0;i<count;i++){uint pid=(uint)Marshal.ReadIntPtr(data,8+i*IntPtr.Size).ToInt64();IntPtr p=OpenProcess(0x1010,false,pid);if(p==IntPtr.Zero){sample.Complete=false;continue;}
     try{bool member;MEM m=new MEM();m.cb=(uint)Marshal.SizeOf(typeof(MEM));if(!IsProcessInJob(p,job,out member)||!member||!GetProcessMemoryInfo(p,ref m,m.cb)){sample.Complete=false;continue;}ulong n=m.PrivateUsage.ToUInt64();sample.PrivateBytes+=n;if(pid==r.ProcessId)sample.MainPrivateBytes=n;}finally{CloseHandle(p);}}
    if(sample.Complete){r.PeakJobPrivateBytesSampled=Max(r.PeakJobPrivateBytesSampled,sample.PrivateBytes);r.PeakJobProcesses=Math.Max(r.PeakJobProcesses,(int)count);}r.JobMemory.Add(sample);
   }finally{Marshal.FreeHGlobal(data);}
  }
  sealed class TestHandles:IDisposable{
   public IntPtr Output,ErrorFile,Input,List,HandleArray;
   bool initialized;
   public TestHandles(string stdout,string stderr){
    try{
     var sa=new SECURITY_ATTRIBUTES{nLength=(uint)Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES)),bInheritHandle=true};
     Output=CreateFileW(stdout,0x40000000,1,ref sa,1,0x80,IntPtr.Zero);Check(Output,"create fresh stdout");
     ErrorFile=CreateFileW(stderr,0x40000000,1,ref sa,1,0x80,IntPtr.Zero);Check(ErrorFile,"create fresh stderr");
     Input=CreateFileW("NUL",0x80000000,3,ref sa,3,0x80,IntPtr.Zero);Check(Input,"open NUL stdin");
     UIntPtr size=UIntPtr.Zero;InitializeProcThreadAttributeList(IntPtr.Zero,1,0,ref size);
     if(size.ToUInt64()==0||size.ToUInt64()>1048576)throw Error("InitializeProcThreadAttributeList size");
     List=Marshal.AllocHGlobal((int)size.ToUInt64());
     if(!InitializeProcThreadAttributeList(List,1,0,ref size))throw Error("InitializeProcThreadAttributeList");
     initialized=true;HandleArray=Marshal.AllocHGlobal(IntPtr.Size*3);
     Marshal.WriteIntPtr(HandleArray,0,Output);Marshal.WriteIntPtr(HandleArray,IntPtr.Size,ErrorFile);Marshal.WriteIntPtr(HandleArray,IntPtr.Size*2,Input);
     // PROC_THREAD_ATTRIBUTE_HANDLE_LIST: no other inheritable host handles
     // may reach the test process, even if its parent has open handles.
     if(!UpdateProcThreadAttribute(List,0,(UIntPtr)0x00020002,HandleArray,(UIntPtr)(uint)(IntPtr.Size*3),IntPtr.Zero,IntPtr.Zero))throw Error("UpdateProcThreadAttribute HANDLE_LIST");
    }catch{Dispose();throw;}
   }
   static void Check(IntPtr h,string op){if(h==IntPtr.Zero||h==new IntPtr(-1))throw Error(op);}
   public void Dispose(){
    if(initialized){DeleteProcThreadAttributeList(List);initialized=false;}
    if(List!=IntPtr.Zero){Marshal.FreeHGlobal(List);List=IntPtr.Zero;}
    if(HandleArray!=IntPtr.Zero){Marshal.FreeHGlobal(HandleArray);HandleArray=IntPtr.Zero;}
    foreach(IntPtr h in new[]{Output,ErrorFile,Input})if(h!=IntPtr.Zero&&h!=new IntPtr(-1))CloseHandle(h);
    Output=ErrorFile=Input=IntPtr.Zero;
   }
  }
  static RunResult Run(string exe,string[] argv,string isolation,int timeoutMs,ExternalDemoResult external,string stdout=null,string stderr=null,bool memoryJob=false){
   // Names are opaque; this desktop is never switched to or shared.
   string before=InputName(),desktopName="HadalBench_"+Guid.NewGuid().ToString("N");
   IntPtr desktop=CreateDesktopW(desktopName,IntPtr.Zero,IntPtr.Zero,0,READOBJECTS|CREATEWINDOW|CREATEMENU|ENUMERATE|WRITEOBJECTS,IntPtr.Zero);
   if(desktop==IntPtr.Zero)throw Error("CreateDesktopW; no default-desktop fallback");
   IntPtr job=IntPtr.Zero,environment=IntPtr.Zero;PROCESS_INFORMATION pi=new PROCESS_INFORMATION();
   bool assigned=false,finished=false;
   Thread driver=null;TestHandles redirects=null;
   RunResult result=new RunResult();if(memoryJob)result.JobMemory=new List<JobMemorySample>();double lastJobSample=-250;
   try{
    if(String.Equals(Name(desktop),InputName(),StringComparison.OrdinalIgnoreCase))throw new InvalidOperationException("Private desktop unexpectedly active");
    job=CreateJobObjectW(IntPtr.Zero,null);if(job==IntPtr.Zero)throw Error("CreateJobObjectW");
    EXTENDED_LIMIT limits=new EXTENDED_LIMIT();limits.BasicLimitInformation.LimitFlags=KILL_ON_JOB_CLOSE;
    if(!SetInformationJobObject(job,9,ref limits,(uint)Marshal.SizeOf(typeof(EXTENDED_LIMIT))))throw Error("SetInformationJobObject");
    string cwd=Path.GetDirectoryName(exe);
    environment=Marshal.StringToHGlobalUni(EnvironmentBlock(isolation,cwd,stdout!=null));
    STARTUPINFO si=new STARTUPINFO();si.cb=(uint)Marshal.SizeOf(typeof(STARTUPINFO));si.lpDesktop=desktopName;
    // Do not set STARTF_USESHOWWINDOW: it overrides the app's first
    // ShowWindow and would silently invalidate input-to-paint measurements.
    StringBuilder line=new StringBuilder(Quote(exe));foreach(string arg in argv)line.Append(' ').Append(Quote(arg));
    if(stdout!=null){
     redirects=new TestHandles(stdout,stderr);
     var ex=new STARTUPINFOEX{StartupInfo=si,lpAttributeList=redirects.List};
     ex.StartupInfo.cb=(uint)Marshal.SizeOf(typeof(STARTUPINFOEX));ex.StartupInfo.dwFlags=0x100;
     ex.StartupInfo.hStdOutput=redirects.Output;ex.StartupInfo.hStdError=redirects.ErrorFile;ex.StartupInfo.hStdInput=redirects.Input;
     if(!CreateProcessEx(exe,line,IntPtr.Zero,IntPtr.Zero,true,CREATE_SUSPENDED|CREATE_UNICODE_ENVIRONMENT|0x00080000,environment,cwd,ref ex,out pi))throw Error("CreateProcessW(private test desktop + handle list)");
     redirects.Dispose();redirects=null;
    }else if(!CreateProcessW(exe,line,IntPtr.Zero,IntPtr.Zero,false,CREATE_SUSPENDED|CREATE_UNICODE_ENVIRONMENT,environment,cwd,ref si,out pi))throw Error("CreateProcessW(private desktop)");
    result.ProcessId=pi.dwProcessId;
    if(!AssignProcessToJobObject(job,pi.hProcess))throw Error("AssignProcessToJobObject (no uncontained fallback)");
    assigned=true;
    Stopwatch watch=Stopwatch.StartNew();
    if(ResumeThread(pi.hThread)!=1)throw Error("ResumeThread");
    if(external!=null){
     uint pid=pi.dwProcessId;
     driver=new Thread(delegate(){ExternalDemo.Drive(desktop,pid,external);});
     driver.IsBackground=true;driver.Name="Hadal isolated demo driver";driver.Start();
    }
    while(watch.ElapsedMilliseconds<timeoutMs){
     if(driver!=null&&!driver.IsAlive){
      result.ControlledStopAfterWorkload=true;
      if(!TerminateJobObject(job,126))throw Error("Terminate completed isolated demo");
      finished=WaitForSingleObject(pi.hProcess,5000)==WAIT_OBJECT_0;
      break;
     }
     Sample(pi.hProcess,result);if(memoryJob&&watch.Elapsed.TotalMilliseconds-lastJobSample>=250){lastJobSample=watch.Elapsed.TotalMilliseconds;SampleJob(job,result,lastJobSample);}
     int remain=timeoutMs-(int)watch.ElapsedMilliseconds;
     uint wait=WaitForSingleObject(pi.hProcess,(uint)Math.Max(0,Math.Min(40,remain)));
     if(wait==WAIT_OBJECT_0){finished=true;break;}
     if(wait==WAIT_FAILED||wait!=WAIT_TIMEOUT)throw Error("WaitForSingleObject");
    }
    if(!finished){
     result.TimedOut=true;
     if(!TerminateJobObject(job,124))throw Error("TerminateJobObject (isolated trial only)");
     finished=WaitForSingleObject(pi.hProcess,5000)==WAIT_OBJECT_0;
    }
    if(driver!=null&&driver.IsAlive){
     if(!driver.Join(5000)){external.Failure="Private demo driver did not terminate after its process exited";external.Completed=false;}
    }
    watch.Stop();result.ElapsedMs=watch.Elapsed.TotalMilliseconds;
    Sample(pi.hProcess,result);
    uint status;if(!GetExitCodeProcess(pi.hProcess,out status))throw Error("GetExitCodeProcess");result.ExitCode=status;
    FILETIME c,e,k,u;if(GetProcessTimes(pi.hProcess,out c,out e,out k,out u))result.CpuMs=Millis(k)+Millis(u);
    IO_COUNTERS io;if(GetProcessIoCounters(pi.hProcess,out io)){result.ReadBytes=io.ReadTransferCount;result.WriteBytes=io.WriteTransferCount;}
    try{result.InputDesktopUnchanged=String.Equals(before,InputName(),StringComparison.OrdinalIgnoreCase);}catch{result.InputDesktopUnchanged=false;}
    return result;
   }finally{
    // On any failure prior to assignment, terminate only the newly created,
    // still-suspended exact handle. Once assigned, close our job to reap any
    // child processes; never search for other Hadal or terminate by name.
    if(pi.hProcess!=IntPtr.Zero&&!assigned&&!finished){TerminateProcess(pi.hProcess,125);WaitForSingleObject(pi.hProcess,5000);}
    if(job!=IntPtr.Zero)CloseHandle(job);
    if(pi.hThread!=IntPtr.Zero)CloseHandle(pi.hThread);
    if(pi.hProcess!=IntPtr.Zero)CloseHandle(pi.hProcess);
    if(redirects!=null)redirects.Dispose();
    if(environment!=IntPtr.Zero)Marshal.FreeHGlobal(environment);
    CloseDesktop(desktop);
   }
  }
  public static RunResult RunUiBench(string exe,string report,string scenario,string mode,int w,int h,string isolation,int timeoutMs){
   string[] modes={"flat","static","motion"};
   string[] scenarios={"short","long","history","composer-steady","repaint","hidden-idle"};
   if(Array.IndexOf(modes,mode)<0||Array.IndexOf(scenarios,scenario)<0)throw new ArgumentException("Only known immutable Build19 benchmark options are allowed");
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(report)||!Path.IsPathRooted(isolation)||File.Exists(report)||Directory.Exists(isolation))throw new ArgumentException("Fresh absolute output paths required");
   Directory.CreateDirectory(isolation);
   return Run(exe,new[]{"--ui-bench",report,scenario,mode,w.ToString(System.Globalization.CultureInfo.InvariantCulture),h.ToString(System.Globalization.CultureInfo.InvariantCulture)},isolation,timeoutMs,null);
  }
  public static RunResult RunExtendedUiBench(string exe,string report,string scenario,string mode,int w,int h,string isolation,int timeoutMs){
   string[] modes={"flat","static","motion"};string[] scenarios={"deep-history","media-history","mixed-composer","emoji-picker","visible-idle","memory-mixed"};
   if(Array.IndexOf(modes,mode)<0||Array.IndexOf(scenarios,scenario)<0||timeoutMs<1000||timeoutMs>240000)throw new ArgumentException("Only synthetic extended cases and bounded duration permitted");
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(report)||!Path.IsPathRooted(isolation)||File.Exists(report)||Directory.Exists(isolation))throw new ArgumentException("Fresh absolute output paths required");Directory.CreateDirectory(isolation);
   return Run(exe,new[]{"--ui-bench",report,scenario,mode,w.ToString(System.Globalization.CultureInfo.InvariantCulture),h.ToString(System.Globalization.CultureInfo.InvariantCulture)},isolation,timeoutMs,null,null,null,true);
  }
  // Build18 has no --ui-bench. Its exact source has a safe hidden demo
  // --bench branch. Measure idle resources only, never ask it to open profile.
  public static RunResult RunLegacyIdle(string exe,string isolation,int durationMs){
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(isolation)||Directory.Exists(isolation)||durationMs<1000||durationMs>30000)throw new ArgumentException("Fresh isolated path and bounded duration required");
   Directory.CreateDirectory(isolation);
   // The old benchmark exits after 90s. The requested short timed trial ends
   // via its private job, hence TimedOut=true is an expected sampling stop,
   // NOT evidence of a UI timeout. Reports must label this separately.
   return Run(exe,new[]{"--bench"},isolation,durationMs,null);
  }
  public static ExternalDemoResult RunExternalDemo(string exe,string isolation,int width,int height,int timeoutMs){
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(isolation)||Directory.Exists(isolation)||width<800||width>1800||height<600||height>1300||timeoutMs<20000||timeoutMs>85000)throw new ArgumentException("Fresh isolated path, common dimensions and bounded 20–85s trial required");
   Directory.CreateDirectory(isolation);
   ExternalDemoResult r=new ExternalDemoResult();r.RequestedWidth=width;r.RequestedHeight=height;
   r.Resource=Run(exe,new[]{"--bench"},isolation,timeoutMs,r);
   if(r.Resource.TimedOut||!r.Resource.ControlledStopAfterWorkload||!r.Resource.InputDesktopUnchanged){r.Completed=false;if(String.IsNullOrEmpty(r.Failure))r.Failure="Process or desktop isolation invariant failed";}
   return r;
  }

  public static RunResult RunIsolatedFixture(string exe,string test,string isolation,string stdout,string stderr,int timeoutMs){
   string[] permitted={"resume_writer::pollable_writer_and_retirement_isolated","resume::prepared_profile_worker_respects_fence","check::notification_worker_replay_windows","inbox::dirty::replay_tests::model_replay_p95","inbox::dirty::replay_tests::hidden_replay_preserves_history_plan"};
   if(Array.IndexOf(permitted,test)<0)throw new ArgumentException("Only audited synthetic storage/update fixtures may be selected");
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(isolation)||!Path.IsPathRooted(stdout)||!Path.IsPathRooted(stderr)||Directory.Exists(isolation)||File.Exists(stdout)||File.Exists(stderr)||String.Equals(stdout,stderr,StringComparison.OrdinalIgnoreCase)||timeoutMs<1000||timeoutMs>120000)throw new ArgumentException("Fresh isolation and output paths, bounded timeout required");
   Directory.CreateDirectory(isolation);return Run(exe,new[]{test,"--exact","--ignored","--nocapture","--test-threads=1"},isolation,timeoutMs,null,stdout,stderr);
  }
  public static RunResult RunMemoryTest(string exe,string test,string isolation,string stdout,string stderr,int timeoutMs){
   string[] permitted={"model::memory_history_tests::visited_chats_baseline","model::memory_history_tests::visited_chats_compacted","resume_writer::memory_aux_tests::archive_baseline","resume_writer::memory_aux_tests::archive_streamed"};
   if(Array.IndexOf(permitted,test)<0)throw new ArgumentException("Only synthetic memory fixtures may be selected");
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(isolation)||!Path.IsPathRooted(stdout)||!Path.IsPathRooted(stderr)||Directory.Exists(isolation)||File.Exists(stdout)||File.Exists(stderr)||String.Equals(stdout,stderr,StringComparison.OrdinalIgnoreCase)||timeoutMs<1000||timeoutMs>120000)throw new ArgumentException("Fresh isolation and output paths, bounded timeout required");
   Directory.CreateDirectory(isolation);return Run(exe,new[]{test,"--exact","--ignored","--nocapture","--test-threads=1"},isolation,timeoutMs,null,stdout,stderr);
  }
  public static RunResult RunTests(string exe,string[] args,string isolation,string stdout,string stderr,int timeoutMs){
   if(!Path.IsPathRooted(exe)||!Path.IsPathRooted(isolation)||!Path.IsPathRooted(stdout)||!Path.IsPathRooted(stderr)||Directory.Exists(isolation)||File.Exists(stdout)||File.Exists(stderr)||String.Equals(stdout,stderr,StringComparison.OrdinalIgnoreCase)||timeoutMs<1000||timeoutMs>900000)throw new ArgumentException("Fresh absolute isolated test/log paths and bounded timeout required");
   if(args==null)args=new string[0];
   foreach(string arg in args)if(arg=="--ignored"||arg=="--include-ignored")throw new ArgumentException("Manual ignored tests may involve live systems; RunTests runs nonignored tests only");
   Directory.CreateDirectory(isolation);
   return Run(exe,args,isolation,timeoutMs,null,stdout,stderr);
  }

 }
}
