// SPDX-License-Identifier: AGPL-3.0-only
using System;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Text;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Json = System.Collections.Generic.Dictionary<string, object>;

[assembly: AssemblyTitle("喵步控制面板")]
[assembly: AssemblyVersion("0.4.26.0")]
[assembly: AssemblyFileVersion("0.4.26.0")]

sealed class ControlPanel {
    static readonly string Root = AppDomain.CurrentDomain.BaseDirectory;
    static readonly string FileName = Path.Combine(Root, "settings.json");
    static readonly string Cats = Path.Combine(Root, "cats");
    static readonly JavaScriptSerializer Serializer = new JavaScriptSerializer();
    static readonly CultureInfo Inv = CultureInfo.InvariantCulture;
    static readonly string[] Titles = {"角色与指针","移动与转向","点击与拖动","滚动与摇动","待机与休息","系统与性能","事件气泡"};
    static readonly string[] Icons = {"\uE771","\uE7C2","\uE962","\uE7AD","\uE708","\uE713","\uE8F2"};
    static readonly string[] Details = {
        "选择猫咪、大小和指针样式。可先在试玩窗口中查看。",
        "调节慢走、快跑和停步的衔接。速度以模型中的移动距离计算。",
        "分别设置按下、长按和移动时的动作。鼠标按键按系统主副键区分。",
        "调整滚轮惯性和摇动灵敏度。减小触发距离，更容易触发动作。",
        "各动作从最后一次操作计时。只按已开启的阶段排序，相邻阶段至少相隔 0.5 秒。",
        "设置系统事件反馈和帧率上限。帧率越高，处理器负载通常越大。",
        "每句最多 8 个字。下方可补全示例。单项留空时沿用同类通用文字。"
    };
    static readonly string[,] SayFields = {
        {"say_click","单击","拍到啦"}, {"say_combo","连击","再来一爪"}, {"say_hold","长按","先按住喵"},
        {"say_drag","拖动","跟我走"}, {"say_select","划词","圈起来啦"}, {"say_scroll","滚动","翻个跟头"}, {"say_shake","摇动","尾巴晃晃"},
        {"say_back","后退","退两步"}, {"say_run","快跑","追上你啦"}, {"say_stop","停步","歇一歇"},
        {"say_sit","坐下","坐会儿"}, {"say_groom","洗脸","舔舔爪"}, {"say_doze","打盹","打个盹"}, {"say_sleep","睡觉","呼噜噜"}, {"say_wake","唤醒","醒啦"}, {"say_wait","忙碌","让我想想"},
        {"say_left","主键","爪印一枚"}, {"say_right","副键","换爪拍"}, {"say_middle","中键","两爪一扑"}, {"say_chord","双键","一起按住"}, {"say_multi","多击","连环拍"}, {"say_release","松开","松爪啦"}, {"say_drag_end","拖完","放这儿啦"},
        {"say_select_end","选完","选好啦"}, {"say_drag_pause","拖动停顿","要放这儿吗"}, {"say_select_pause","划词停顿","读到这儿"},
        {"say_scroll_up","上滚","往上翻"}, {"say_scroll_down","下滚","往下翻"}, {"say_scroll_end","停滚","停稳啦"}, {"say_soft_shake","轻摇","好舒服呀"}, {"say_hard_shake","重摇","晕乎乎"}, {"say_text","文本区","来写字呀"},
        {"say_move","起步","出发喵"}, {"say_walk","慢走","踮着爪走"}, {"say_turn","急转","拐个弯"}, {"say_brake","急停","刹住啦"}, {"say_reposition","挪位","挪一挪"}, {"say_lie","趴下","趴一会儿"}, {"say_stretch","伸展","伸个懒腰"}, {"say_wait_end","忙完","好啦"},
        {"say_edge","贴边","到边啦"}, {"say_resize","缩放","拉一拉"}, {"say_forbidden","禁止","过不去喵"}, {"say_link","链接","点开看看"}, {"say_volume_up","调高","大声点"}, {"say_volume_down","调低","轻一点"}, {"say_mute","静音","嘘"}, {"say_unmute","恢复音量","听见啦"}
    };
    static readonly int[] GroupOffsets={0,16,32,SayFields.GetLength(0)};
    static readonly string[] CaptionGroups={"通用动作","按键与滚动","移动与系统"};
    int captionGroup;
    readonly RadioButton[] captionTabs=new RadioButton[CaptionGroups.Length];
    readonly UniformGrid[] captionGrids=new UniformGrid[CaptionGroups.Length];
    readonly Grid root;
    readonly StackPanel body;
    readonly Window window;
    readonly RadioButton[] nav = new RadioButton[Titles.Length];
    readonly HashSet<string> changed = new HashSet<string>();
    readonly HashSet<string> rendered = new HashSet<string>();
    readonly Json defaults, values;
    Json disk;
    string snapshot, catStamp;
    int current;
    TextBlock modeHint, clickHint, napHint;
    readonly Dictionary<string,TextBox> sayings = new Dictionary<string,TextBox>();
    Button clearSayings, fillSayings, undoSayings;
    // Only values inserted this session and not edited since can be undone.
    readonly HashSet<string> inserted=new HashSet<string>();
    TextBlock sayingCount;
    bool building;
    readonly DispatcherTimer watch = new DispatcherTimer();
    readonly List<KeyValuePair<string,string>> skins = new List<KeyValuePair<string,string>>();

    static string ReadBounded(string path, int max) {
        using(var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
            if (file.Length > max) throw new IOException("文件过大，无法读取 " + Path.GetFileName(path));
            using (var reader = new StreamReader(file,Encoding.UTF8,true)) return reader.ReadToEnd();
        }
    }
    static string ReadProfile() { return File.Exists(FileName) ? ReadBounded(FileName,65536) : "{}"; }
    Json Parse(string source) {
        var obj = Serializer.Deserialize<Json>(source);
        if (obj == null) throw new InvalidDataException("配置文件内容为空。");
        Json result = new Json(defaults);
        foreach(var p in obj) result[p.Key] = p.Value;
        // JavaScriptSerializer preserves the scale of a decimal such as
        // 1.0. Use the same integer values for selection, display and save.
        Action<string,int,int> whole=(key,min,max)=>{
            double n=Convert.ToDouble(result[key],Inv);
            result[key]=(int)Math.Round(Math.Max(min,Math.Min(max,n)));
        };
        whole("size",0,2);
        whole("fps",30,144);
        whole("transition_fps",30,144);
        whole("idle_fps",20,144);
        whole("sleep_fps",12,144);
        whole("follow_position",0,8);
        whole("idle_position",0,8);
        whole("follow_ms",0,140);
        whole("chord_ms",0,150);
        return result;
    }
    static void Commit(string path, Json obj) {
        string tmp = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try {
            var bytes = new UTF8Encoding(false).GetBytes(Serializer.Serialize(obj));
            if (bytes.Length > 65536) throw new IOException("设置不能超过 64 KB。");
            File.WriteAllBytes(tmp, bytes);
            if (File.Exists(path)) File.Replace(tmp,path,null); else File.Move(tmp,path);
        } finally { if (File.Exists(tmp)) File.Delete(tmp); }
    }
    static void Validate(Json obj) {
        // Numeric inputs accept hundredths. Decimal arithmetic keeps exact
        // half-second gaps valid, including values such as 1.57 and 2.07.
        Func<string,decimal> n = k => Convert.ToDecimal(obj[k],Inv);
        Func<string,bool> on = k => Convert.ToBoolean(obj[k],Inv);
        if (on("walk") && on("run") && n("run_speed") < n("walk_speed") + 1)
            throw new ArgumentException("快跑速度至少应比慢走速度高 1。");
        if (on("soft_shake") && on("hard_shake") && n("spin_px") < n("shake_px") + 1)
            throw new ArgumentException("重摇距离至少应比轻摇距离多 1 像素。");
        if (n("blink_min_s") > n("blink_max_s"))
            throw new ArgumentException("最短眨眼间隔不能比最长眨眼间隔长。");
        if (n("ear_min_s") > n("ear_max_s"))
            throw new ArgumentException("最短动耳间隔不能比最长动耳间隔长。");
        var steps = new[]{"sit","stretch","lie","sleep"};
        var names = new[]{"坐下","伸懒腰","趴下","睡觉"};
        int previous=-1;
        for (int i=0;i<steps.Length;i++) {
            if (!on(steps[i])) continue;
            if (previous>=0 && n(steps[i]+"_after") < n(steps[previous]+"_after") + 0.5m)
                throw new ArgumentException(names[i]+"至少要比"+names[previous]+"晚 0.5 秒。");
            previous=i;
        }
    }
    static bool EqualValue(object a, object b) {
        return Convert.ToString(a, Inv)==Convert.ToString(b, Inv);
    }
    void Edit(string key, object value) {
        if (building) return;
        inserted.Remove(key);
        values[key] = value;
        if (key=="cursor" && current==0 && modeHint!=null) modeHint.Text=PointerDescription();
        if (key=="click_speed" && current==2 && clickHint!=null) clickHint.Text=ClickDescription();
        if (current==4 && napHint!=null && (key=="nap_after" || key=="quick_nap" || key=="sleep" || key=="sleep_after" || key=="nap_cancel")) napHint.Text=NapDescription();
        if (EqualValue(value,disk[key])) changed.Remove(key); else changed.Add(key);
        Status(changed.Count == 0 ? "设置已同步" : "有未应用的更改");
    }
    void Merge(Json next) {
        foreach(var p in next) {
            if (!changed.Contains(p.Key)) {
                if(inserted.Contains(p.Key) && !EqualValue(values[p.Key],p.Value))inserted.Remove(p.Key);
                values[p.Key] = p.Value;
            }
            else if (EqualValue(values[p.Key],p.Value)) changed.Remove(p.Key);
        }
        disk = next;
    }
    void Sync() {
        if (Keyboard.FocusedElement is TextBox || Mouse.Captured != null) return;
        try {
            string s = ReadProfile();
            bool same = s == snapshot;
            if (!same) { Merge(Parse(s)); snapshot=s; }
            if (current==0 && catStamp != CatStamp()) { ReadCats(); ShowPage(0,true); }
            else if (!same) ShowPage(current,true);
            if (!same) Status(changed.Count>0 ? "已同步其他设置，本地更改仍待应用" : "已同步托盘设置");
        } catch (Exception ex) { Status("同步失败，"+ex.Message,true); }
    }
    bool Apply() {
        try {
            Keyboard.ClearFocus();
            Merge(Parse(ReadProfile()));
            var merged = new Json(disk);
            foreach (string key in changed) merged[key]=values[key];
            Validate(merged);
            Commit(FileName,merged);
            snapshot = Serializer.Serialize(merged);
            changed.Clear();
            inserted.Clear();
            Merge(merged);
            ShowPage(current,true);
            Status("设置已应用");
            return true;
        } catch (Exception ex) { Status(ex.Message,true); return false; }
    }
    void Reset() {
        foreach (var p in defaults) Edit(p.Key,p.Value);
        if(skins.Count!=0 && !skins.Any(c=>c.Key==(string)values["skin"])) Edit("skin",skins[0].Key);
        ShowPage(current,true);
        Status("已恢复默认值，点击“应用设置”保存");
    }
    void Start(string file, string args) {
        try {
            var path=Path.Combine(Root,file);
            if (!File.Exists(path) && !Directory.Exists(path)) throw new IOException("找不到 "+file+"，请完整解压程序包。");
            if (file=="MiaoStep.exe" && !Apply()) return;
            Process.Start(new ProcessStartInfo(path,args){WorkingDirectory=Root,UseShellExecute=true});
        } catch (Exception ex) { Status(ex.Message,true); }
    }

    T Get<T>(string id) where T:class { return (T)root.FindName(id); }
    static Brush Color(string hex) { return (Brush)new BrushConverter().ConvertFromString(hex); }
    static TextBlock Label(string text,double size=14,string color=null, bool bold=false) {
        var t = new TextBlock { Text=text,FontSize=size,VerticalAlignment=VerticalAlignment.Center,TextTrimming=TextTrimming.CharacterEllipsis };
        if(color!=null)t.Foreground=Color(color);
        if(bold)t.FontWeight=FontWeights.SemiBold;
        return t;
    }
    void Status(string text,bool error=false) {
        var status=Get<TextBlock>("Status");
        status.Text=text; status.ToolTip=text;
        status.Foreground=Color(error?"#AE3F23":changed.Count>0?"#975D1D":"#47695B");
    }
    static BitmapImage Picture(string path) {
        if(!File.Exists(path))return null;
        try {
            var b = new BitmapImage(); b.BeginInit(); b.CacheOption=BitmapCacheOption.OnLoad;
            b.CreateOptions=BitmapCreateOptions.IgnoreImageCache; b.UriSource=new Uri(Path.GetFullPath(path)); b.EndInit(); b.Freeze(); return b;
        } catch { return null; }
    }
    RadioButton Choice(string style,string group,object content,bool selected,Action click) {
        var r=new RadioButton{Style=(Style)root.FindResource(style),Content=content,GroupName=group,IsChecked=selected};
        r.Checked+=delegate{if(!building)click();};
        return r;
    }
    Button SmallButton(string text,Action action) {
        var b=new Button{Content=text,FontSize=12,Padding=new Thickness(10,0,10,0),Height=30,Margin=new Thickness(0,0,7,0)};
        b.Click+=delegate{action();};
        return b;
    }
    void Group(string title) {
        var t=Label(title,13,"#17624A",true);
        t.Margin=new Thickness(0,current==1||current==4||current==5?7:12,0,3);
        body.Children.Add(t);
    }
    TextBlock Hint(string text) {
        var t=Label(text,12,"#63766D");
        t.TextWrapping=TextWrapping.Wrap;t.Margin=new Thickness(0,7,0,2);
        body.Children.Add(t);
        return t;
    }
    string PointerDescription() {
        switch(values["cursor"] as string){
            case "native": return "猫咪跟随鼠标，保留系统和应用原有的全部指针样式。";
            case "dot": return "只将普通箭头换成金色圆点。文本、链接、窗口缩放和文件拖放等指针保持原样。";
            default: return "普通指针为空心环，移到链接上变为实心圆。支持 12 种标准指针，自定义指针和文件拖放图标保持原样。";
        }
    }
    string NapDescription() {
        if(!Convert.ToBoolean(values["sleep"]))return "开启“睡觉”后，猫咪被短暂唤醒时可以更快入睡。";
        if(!Convert.ToBoolean(values["quick_nap"]))return "短暂唤醒后，猫咪仍按上方的正常时间表休息。";
        double delay=Convert.ToDouble(values["nap_after"],Inv);
        if(delay>=Convert.ToDouble(values["sleep_after"],Inv))return "当前仍按正常时间表休息。将再睡时间调到比“睡觉”更短，即可提前入睡。";
        return String.Format(Inv,"短暂唤醒后约 {0:0.##} 秒再睡。连续移动或按住超过约 {1:0.##} 秒，恢复正常时间表。",delay,values["nap_cancel"]);
    }
    string ClickDescription() {
        double speed=Math.Max(.5,Math.Min(2,Convert.ToDouble(values["click_speed"], Inv)));
        double duration=(.4+.6/1.25)/speed;
        return String.Format(Inv,"当前速度下，点按一次的单爪动作约 {0:0.00} 秒，双爪约 {1:0.00} 秒。连续点击时会加快衔接。",.42*duration,.52*duration);
    }
    Grid Row(double h,params int[] widths) {
        var g=new Grid{Height=current==0?h:h-7};
        foreach(int w in widths)g.ColumnDefinitions.Add(new ColumnDefinition{ Width= w<=0 ? new GridLength(Math.Max(-w,1),GridUnitType.Star) : new GridLength(w) });
        body.Children.Add(new Border{Child=g, BorderBrush=Color("#E7EDE9"),BorderThickness=new Thickness(0,0,0,1)});
        return g;
    }
    static void Put(Grid g,int col,UIElement child) { Grid.SetColumn(child,col); g.Children.Add(child); }
    ToggleButton Switch(string key,string name) {
        rendered.Add(key);
        var button=new ToggleButton{Style=(Style)root.FindResource("Switch"),IsChecked=Convert.ToBoolean(values[key])};
        AutomationProperties.SetName(button,name);
        AutomationProperties.SetAutomationId(button,key);
        button.Click+=delegate{Edit(key,button.IsChecked==true);};
        return button;
    }
    void Pair(string key,string title,string key2,string title2) {
        var row=Row(45,-1,45,45,-1,45);
        Put(row,0,Label(title)); Put(row,1,Switch(key,title));
        Put(row,3,Label(title2)); Put(row,4,Switch(key2,title2));
    }
    void Single(string key,string title) {
        var row=Row(45,-1,45);
        Put(row,0,Label(title));Put(row,1,Switch(key,title));
    }
    static string CleanBubble(string source, out int count) {
        string plain=new string(source.Where(c=>!Char.IsControl(c)).ToArray()).Trim();
        return UnicodePrefix(plain,8,out count);
    }
    // Rust's .chars().take() counts scalar values, not UTF-16 code units.
    static string UnicodePrefix(string plain, int limit, out int count) {
        int end=0;
        count=0;
        for(int i=0;i<plain.Length;){
            if(Char.IsSurrogatePair(plain,i))i+=2;
            else if(Char.IsSurrogate(plain[i]))throw new InvalidDataException("文字中有不完整的字符。");
            else i++;
            if(++count<=limit)end=i;
        }
        return plain.Substring(0,end);
    }
    void Bubble() {
        rendered.Add("bubble_text");
        var row=Row(47,153,0,64,45);
        Put(row,0,Label("喵叫文字气泡"));
        var edit=new TextBox{BorderThickness=new Thickness(0),Background=Brushes.Transparent,VerticalContentAlignment=VerticalAlignment.Center,Padding=new Thickness(7,0,7,0),Text=Convert.ToString(values["bubble_text"],Inv)};
        AutomationProperties.SetName(edit,"气泡文字，最多 8 个字，留空自动选择");
        AutomationProperties.SetAutomationId(edit,"bubble_text");
        var placeholder=Label("自动 · MEOW! / MEOW",13,"#708078");
        placeholder.Margin=new Thickness(10,0,0,0);placeholder.IsHitTestVisible=false;
        var input=new Grid();
        input.Children.Add(edit);input.Children.Add(placeholder);
        Put(row,1,new Border {Background=Brushes.White, BorderBrush=Color("#D8E2DC"),BorderThickness=new Thickness(1),Child=input,Height=30,CornerRadius=new CornerRadius(6)});
        var counter=Label("",12);
        counter.HorizontalAlignment=HorizontalAlignment.Center;
        Put(row,2,counter);
        Put(row,3,Switch("bubble","显示音量文字气泡"));
        Func<string> update=delegate{
            int count;
            string value=CleanBubble(edit.Text,out count);
            placeholder.Visibility=edit.Text.Length==0?Visibility.Visible:Visibility.Collapsed;
            counter.Text=count+" / 8";
            counter.Foreground=Color(count>8?"#AE3F23":"#647A70");
            return value;
        };
        update();
        edit.TextChanged+=delegate{
            try { Edit("bubble_text",update()); }
            catch(InvalidDataException) { } // Wait for the second UTF-16 code unit.
        };
        edit.LostKeyboardFocus+=delegate{edit.Text=Convert.ToString(values["bubble_text"],Inv);};
        Hint("音量反应开启时生效。支持中英文，保留前 8 个字。留空时根据音量自动选择文字。");
    }
    IEnumerable<string> GroupKeys(int group) {
        for(int i=GroupOffsets[group];i<GroupOffsets[group+1];i++)yield return SayFields[i,0];
    }
    void UpdateSayingCount() {
        Func<string,bool> filled = key => !String.IsNullOrWhiteSpace(Convert.ToString(values[key],Inv));
        int count=sayings.Keys.Count(filled);
        int here=GroupKeys(captionGroup).Count(filled);
        sayingCount.Text=String.Format(Inv,"本组已填 {0} 条，共 {1} / {2} 条。",here,count,sayings.Count);
        clearSayings.IsEnabled=here!=0;
        fillSayings.IsEnabled=here<GroupOffsets[captionGroup+1]-GroupOffsets[captionGroup];
        undoSayings.Visibility=GroupKeys(captionGroup).Any(inserted.Contains)?Visibility.Visible:Visibility.Collapsed;
    }
    void FillExamples() {
        for(int i=GroupOffsets[captionGroup];i<GroupOffsets[captionGroup+1];i++){
            string key=SayFields[i,0];
            if(!String.IsNullOrWhiteSpace(sayings[key].Text))continue;
            sayings[key].Text=SayFields[i,2];
            inserted.Add(key);
        }
        UpdateSayingCount();
    }
    void SwitchCaptions(int group) {
        captionGroup=group;
        for(int i=0;i<captionGrids.Length;i++)
            captionGrids[i].Visibility=i==group?Visibility.Visible:Visibility.Collapsed;
        UpdateSayingCount();
    }
    Grid Saying(string key,string title) {
        rendered.Add(key);
        var row=new Grid{Height=38};
        row.ColumnDefinitions.Add(new ColumnDefinition{Width=new GridLength(60)});
        row.ColumnDefinitions.Add(new ColumnDefinition());
        Put(row,0,Label(title,13));
        var edit=new TextBox{
            Text=Convert.ToString(values[key],Inv),BorderThickness=new Thickness(0),
            Background=Brushes.Transparent,VerticalContentAlignment=VerticalAlignment.Center,
            Padding=new Thickness(6,0,4,0),ToolTip=title+"时显示，最多保留前 8 个字"
        };
        AutomationProperties.SetName(edit,title+"气泡文字");
        AutomationProperties.SetAutomationId(edit,key);
        sayings.Add(key,edit);
        var count=Label("",11,"#74857D");
        count.Width=28;
        count.TextAlignment=TextAlignment.Center;
        var input=new DockPanel();
        DockPanel.SetDock(count,Dock.Right);
        input.Children.Add(count);
        input.Children.Add(edit);
        var box=new Border{Child=input,Height=32,BorderThickness=new Thickness(1),
            Background=Brushes.White,CornerRadius=new CornerRadius(6)};
        Put(row,1,box);
        Action refresh=delegate {
            int n;
            string value;
            try {value=CleanBubble(edit.Text,out n);}
            catch(InvalidDataException) {return;} // Wait for a complete IME character.
            count.Text=n==0 && !edit.IsKeyboardFocused ? "" : n+"/8";
            count.Foreground=Color(n>8?"#AE3F23":"#74857D");
            box.BorderBrush=Color(n>8?"#CE765F":edit.IsKeyboardFocused?"#30916B":"#D8E2DC");
            if(!building && !EqualValue(values[key],value)){
                Edit(key,value);
                UpdateSayingCount();
            }
        };
        // Keep the IME composition untouched. Trim on focus loss, with a
        // Unicode scalar limit rather than a UTF-16 TextBox.MaxLength.
        edit.TextChanged+=delegate{refresh();};
        edit.GotKeyboardFocus+=delegate{refresh();};
        edit.LostKeyboardFocus+=delegate{
            edit.Text=Convert.ToString(values[key],Inv);
            refresh();
        };
        refresh();
        return row;
    }
    void EventBubbles() {
        Number("say_seconds","显示时长",.4,3,.1,"秒");
        var tabs=new UniformGrid{Rows=1,Margin=new Thickness(0,8,-6,6)};
        body.Children.Add(tabs);
        for(int group=0;group<CaptionGroups.Length;group++) {
            int page=group;
            var tab=Choice("Option","caption-group",CaptionGroups[page],captionGroup==page,()=>SwitchCaptions(page));
            tab.Margin=new Thickness(0,0,6,0);
            captionTabs[page]=tab;
            tabs.Children.Add(tab);
            var columns=new UniformGrid{Columns=2,Margin=new Thickness(-7,0,-7,0)};
            int perColumn=(GroupOffsets[group+1]-GroupOffsets[group])/2;
            for(int side=0;side<2;side++){
                var column=new StackPanel{Margin=new Thickness(7,0,7,0)};
                for(int i=0;i<perColumn;i++){
                    int index=GroupOffsets[group]+side*perColumn+i;
                    column.Children.Add(Saying(SayFields[index,0],SayFields[index,1]));
                }
                columns.Children.Add(column);
            }
            captionGrids[page]=columns;
            body.Children.Add(columns);
        }
        var footer=new DockPanel{Margin=new Thickness(0,8,0,0)};
        clearSayings=SmallButton("清空本组",delegate{
            foreach(var key in GroupKeys(captionGroup))sayings[key].Clear();
        });
        clearSayings.ToolTip="只清空当前组。点击“应用设置”后保存。";
        fillSayings=SmallButton("补全示例",FillExamples);
        fillSayings.ToolTip="只补本组空白项，保留已填文字。点击“应用设置”后保存。";
        fillSayings.Background=Color("#E7F5EE");
        fillSayings.Foreground=Color("#17624A");
        undoSayings=SmallButton("撤回示例",delegate{
            foreach(var key in GroupKeys(captionGroup).Where(inserted.Contains))sayings[key].Clear();
        });
        undoSayings.ToolTip="只撤回本组尚未应用的示例，保留你改过的文字。";
        foreach(var button in new[]{clearSayings,undoSayings,fillSayings}) {
            button.Margin=new Thickness(8,0,0,0);
            DockPanel.SetDock(button,Dock.Right);
            footer.Children.Add(button);
        }
        sayingCount=Label("",12,"#63766D");
        sayingCount.TextWrapping=TextWrapping.Wrap;
        footer.Children.Add(sayingCount);
        body.Children.Add(footer);
        SwitchCaptions(captionGroup);
    }
    void Number(string key,string title,double min,double max,double step,string unit,string toggle=null) {
        rendered.Add(key);
        var row=Row(47,153,0,10,61,55,45);
        Put(row,0,Label(title));
        double original=Math.Max(min,Math.Min(max,Convert.ToDouble(values[key],Inv)));
        var slider=new Slider{Minimum=min,Maximum=max,Value=original,TickFrequency=step,SmallChange=step,LargeChange=step*5,IsSnapToTickEnabled=true,IsMoveToPointEnabled=true,VerticalAlignment=VerticalAlignment.Center};
        var edit=new TextBox{FontFamily=new FontFamily("Segoe UI"),FontSize=14,TextAlignment=TextAlignment.Center,BorderThickness=new Thickness(0),Background=Brushes.Transparent,VerticalContentAlignment=VerticalAlignment.Center,Text=original.ToString("0.##",Inv)};
        var unitLabel=Label(unit,12,"#647A70");unitLabel.Margin=new Thickness(7,0,0,0);
        Put(row,1,slider);
        Put(row,3,new Border {Background=Brushes.White, BorderBrush=Color("#D8E2DC"), BorderThickness=new Thickness(1), Child=edit,Height=30,CornerRadius=new CornerRadius(6)});
        Put(row,4,unitLabel);
        if(toggle!=null)Put(row,5,Switch(toggle,title));
        AutomationProperties.SetName(slider,title);AutomationProperties.SetName(edit,title+"数值");
        AutomationProperties.SetAutomationId(slider,key);
        slider.ToolTip=edit.ToolTip=min.ToString(Inv)+" – "+max.ToString(Inv)+" "+unit;
        Action<double> update = n=>{
            double value=Math.Round(Math.Max(min,Math.Min(max,n)),2);
            bool integer=key=="fps"||key.EndsWith("_fps",StringComparison.Ordinal)||key=="follow_ms"||key=="chord_ms";
            if(integer)value=Math.Round(value);
            edit.Text=value.ToString("0.##",Inv);
            Edit(key,integer?(object)(int)value:value);
        };
        slider.ValueChanged+=delegate{update(slider.Value);};
        edit.GotKeyboardFocus+=delegate{edit.SelectAll();};
        Action finish=delegate{
            double n;
            if(!Double.TryParse(edit.Text.Trim(),NumberStyles.AllowDecimalPoint|NumberStyles.AllowLeadingSign,Inv,out n)||double.IsNaN(n)||double.IsInfinity(n))n=slider.Value;
            if(key=="fps"||key.EndsWith("_fps",StringComparison.Ordinal)||key=="follow_ms"||key=="chord_ms")n=Math.Round(n);
            slider.Value=Math.Round(Math.Max(min,Math.Min(max,n)),2);
            update(slider.Value);
        };
        edit.LostKeyboardFocus+=delegate{finish();};
        edit.PreviewKeyDown+=(s,e)=>{if(e.Key==Key.Enter){finish();Keyboard.ClearFocus();e.Handled=true;}};
    }
    void Segments(string key,string label,string[] labels,object[] data) {
        rendered.Add(key);
        var row=Row(57,126,0);
        Put(row,0,Label(label));
        var choices=new UniformGrid{Rows=1,Margin=new Thickness(0,9,-6,9)};
        Put(row,1,choices);
        for(int i=0;i<data.Length;i++) {
            var v=data[i];
            object content=labels[i];
            if(key=="cursor") {
                var line=new StackPanel{Orientation=Orientation.Horizontal};
                if((string)v=="native") {
                    line.Children.Add(new System.Windows.Shapes.Path{Data=Geometry.Parse("M 1,0 L 1,15 4,12 7,18 10,16 7,10 12,10 Z"),Fill=Brushes.White,Stroke=Brushes.Black,StrokeThickness=1.25,VerticalAlignment=VerticalAlignment.Center});
                } else {
                    bool dot=(string)v=="dot";
                    var shape=new System.Windows.Shapes.Ellipse{Stroke=dot?Brushes.White:Brushes.Black,StrokeThickness=2,Fill=dot?Color("#E9B637"):Brushes.Transparent,Width=11,Height=11};
                    line.Children.Add(shape);
                }
                var caption=Label(labels[i],13);
                caption.Margin=new Thickness(8,0,0,0);line.Children.Add(caption);
                content=line;
            }
            var r=Choice("Option",key,content,EqualValue(values[key],v),()=>Edit(key,v));
            AutomationProperties.SetName(r,labels[i]);
            r.Margin=new Thickness(0,0,6,0);
            choices.Children.Add(r);
        }
    }
    string[] Files() {
        return Directory.Exists(Cats)
          ? Directory.GetFiles(Cats).Where(f=>Path.GetExtension(f).Equals(".json",StringComparison.OrdinalIgnoreCase)).OrderBy(f=>f,StringComparer.Ordinal).Take(64).ToArray()
          : new string[0];
    }
    string CatStamp() {
        return String.Join("|", Files().Select(f=>f+File.GetLastWriteTimeUtc(f).Ticks.ToString(Inv)));
    }
    static string CatName(string path) {
        if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0) throw new IOException("请选择角色 JSON 文件。");
        Json obj = Serializer.Deserialize<Json>(ReadBounded(path,1048576));
        if (obj == null || !obj.ContainsKey("name") || !(obj["name"] is string)) throw new IOException("角色文件缺少名称。");
        string plain = new string(((string)obj["name"]).Trim().Where(c=>c!='&'&&!Char.IsControl(c)).ToArray());
        int count;
        string name = UnicodePrefix(plain,40,out count);
        if (name.Length==0) throw new IOException("请先在编辑器中填写角色名。");
        if (obj.ContainsKey("style") && !new[]{"black","columbia","sesame","classic"}.Contains(obj["style"] as string)) throw new IOException("角色类型无效。");
        return name;
    }
    int ignored;
    void ReadCats() {
        skins.Clear();
        ignored=0;
        foreach (string file in Files()) {
            try {
                string name=CatName(file);
                if (skins.Any(s=>s.Key==name)){ ignored++;continue; }
                skins.Add(new KeyValuePair<string,string>(name,file));
            } catch { ignored++; }
        }
        catStamp=CatStamp();
    }
    // Ask the bundled renderer to validate the entire document and draw its
    // eight-view sheet. This path never starts the desktop cursor mode.
    static byte[] Portrait(string json) {
        string sheet=Path.Combine(Path.GetTempPath(),"MiaoStep-"+Guid.NewGuid().ToString("N")+".bmp");
        try {
            string exe=Path.Combine(Root,"MiaoStep.exe");
            if(!File.Exists(exe))throw new IOException("请将面板与 MiaoStep.exe 放在一起。");
            var info=new ProcessStartInfo(exe,"--sheet \""+json+"\" \""+sheet+"\"") {
                UseShellExecute=false, CreateNoWindow=true, WorkingDirectory=Root
            };
            using(var renderer=Process.Start(info)) {
                if(!renderer.WaitForExit(15000))throw new IOException("生成预览超时，请检查角色文件。");
                if(renderer.ExitCode!=0)throw new IOException("角色数据无效，请在角色编辑器中检查颜色、尺寸和配件。");
            }
            var image=Picture(sheet);
            if(image==null || image.PixelWidth!=1280 || image.PixelHeight!=640)throw new IOException("无法读取角色预览。");
            const int side=320;
            var tile=new CroppedBitmap(image,new Int32Rect(0,0,side,side));
            var source=new FormatConvertedBitmap(tile,PixelFormats.Bgra32,null,0);
            byte[] pixels=new byte[side*side*4];
            source.CopyPixels(pixels,side*4,0);
            // Strip only the flat background connected to the outside.
            var queue=new Queue<int>();
            Action<int> visit=i=>{
                int p=i*4;
                if(pixels[p+3]!=0 && pixels[p]==234 && pixels[p+1]==234 && pixels[p+2]==234) {
                    pixels[p+3]=0;queue.Enqueue(i);
                }
            };
            for(int i=0;i<side;i++) {visit(i);visit(side*(side-1)+i);visit(i*side);visit(i*side+side-1);}
            while(queue.Count>0) {
                int i=queue.Dequeue();
                if(i%side>0)visit(i-1);
                if(i%side<side-1)visit(i+1);
                if(i>=side)visit(i-side);
                if(i<side*(side-1))visit(i+side);
            }
            var result=BitmapSource.Create(side,side,96,96,PixelFormats.Bgra32,null,pixels,side*4);
            var encoder=new PngBitmapEncoder();encoder.Frames.Add(BitmapFrame.Create(result));
            using(var stream=new MemoryStream()){encoder.Save(stream);return stream.ToArray();}
        } finally { if(File.Exists(sheet))File.Delete(sheet); }
    }
    static void SavePortrait(string path, byte[] image, bool replace) {
        Directory.CreateDirectory(Path.GetDirectoryName(path));
        string tmp = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try {
            File.WriteAllBytes(tmp,image);
            if(replace && File.Exists(path))File.Replace(tmp,path,null);
            else File.Move(tmp,path);
        } finally { if(File.Exists(tmp))File.Delete(tmp); }
    }
    void Import() {
        var picker=new Microsoft.Win32.OpenFileDialog{Filter="角色 JSON 文件|*.json",Title="选择猫咪角色"};
        if (picker.ShowDialog(window)!=true)return;
        try {
            string file=picker.FileName;
            string name=CatName(file);
            ReadCats();
            var existing=skins.FirstOrDefault(c=>c.Key==name);
            if(existing.Key!=null && !String.Equals(existing.Value,file,StringComparison.OrdinalIgnoreCase))throw new IOException("已有同名角色，请先在编辑器中改名。");
            string preview=Path.Combine(Root,"thumbnails",Path.GetFileNameWithoutExtension(file)+".png");
            string dest=Path.Combine(Cats,Path.GetFileName(file));
            if(existing.Key==null) {
                if(Files().Length>=64)throw new IOException("角色文件已达到 64 个。");
                Directory.CreateDirectory(Cats);
                if (File.Exists(dest)||File.Exists(preview)) throw new IOException("文件名已存在，请先改名。");
            }
            // Explicit re-import of the same file must validate the latest
            // document and refresh the portrait, even when the name is unchanged.
            byte[] portrait=Portrait(file);
            if(existing.Key==null)File.Copy(file,dest,false);
            SavePortrait(preview,portrait,existing.Key!=null);
            ReadCats();
            Edit("skin",name);
            ShowPage(0);
            Status("已选择 "+name+"，请应用设置");
        } catch (Exception ex){Status(ex.Message,true);}
    }
    void Appearance() {
        rendered.Add("skin");
        var tools=new DockPanel {Margin=new Thickness(0,6,0,12)};
        var compare=SmallButton("指针测试",()=>Start("MiaoStep-Compare.html",""));
        compare.Margin=new Thickness(8,0,0,0);
        compare.ToolTip="启动桌面模式后，打开本地测试页查看 12 种指针。";
        DockPanel.SetDock(compare,Dock.Right);
        tools.Children.Add(compare);
        var menu=new WrapPanel {Orientation=Orientation.Horizontal};
        menu.Children.Add(SmallButton("导入角色",Import));
        menu.Children.Add(SmallButton("角色编辑器",()=>Start("Editor.html","")));
        menu.Children.Add(SmallButton("打开文件夹",()=>{Directory.CreateDirectory(Cats);Start("cats","");}));
        menu.Children.Add(SmallButton("刷新",()=>{ReadCats();ShowPage(0);Status("已读取 "+skins.Count+" 个角色");}));
        tools.Children.Add(menu);
        body.Children.Add(tools);
        var gallery = new UniformGrid {Columns=skins.Count==4 || skins.Count>6 ? 4 : 3,Margin=new Thickness(0,0,-10,0)};
        foreach(var entry in skins) {
            string name=entry.Key;
            var card=new StackPanel();
            var avatar=Picture(Path.Combine(Root,"thumbnails",Path.GetFileNameWithoutExtension(entry.Value)+".png"));
            if(avatar!=null) {
                var img=new Image { Source=avatar,Height=98,Stretch=Stretch.Uniform,RenderTransformOrigin=new Point(.5,.5),RenderTransform=new ScaleTransform(1.36,1.36) };
                RenderOptions.SetBitmapScalingMode(img,BitmapScalingMode.HighQuality);card.Children.Add(img);
            } else {
                var glyph=Label(name.Substring(0,Char.IsSurrogatePair(name,0)?2:1),28,"#246C50",true);
                glyph.HorizontalAlignment=HorizontalAlignment.Center;
                card.Children.Add(new Border{Background=Color("#DDEFE6"),CornerRadius=new CornerRadius(31),Width=62,Height=62,Margin=new Thickness(0,18,0,18),Child=glyph});
            }
            var caption=Label(name,14,null,true);
            caption.HorizontalAlignment=HorizontalAlignment.Center;caption.MaxWidth=136;
            card.Children.Add(caption);
            var radio=Choice("Option","skin",card,EqualValue(values["skin"],name),()=>Edit("skin",name));
            radio.Margin=new Thickness(0,0,10,9); radio.Height=147;
            radio.ToolTip=name+Environment.NewLine+Path.GetFileName(entry.Value);
            AutomationProperties.SetName(radio,name);gallery.Children.Add(radio);
        }
        if(skins.Count>0) {
            body.Children.Add(gallery);
            if(!skins.Any(c=>c.Key==(string)values["skin"]))Hint("当前角色文件不可用，请重新选择猫咪。");
        } else Hint("这里还没有猫咪。请导入角色 JSON，或打开编辑器创建一个。");
        if(ignored>0) Hint("已跳过 "+ignored+" 个同名或无法读取的文件。");
        Group("显示方式");
        Segments("size","猫咪大小",new[]{"小号","中号","大号"},new object[]{0,1,2});
        Segments("cursor","桌面指针",new[]{"空心定位环","系统指针","金色点击点"},new object[]{"ring","native","dot"});
        modeHint=Hint(PointerDescription());
        Number("shadow_strength","落地阴影浓度",0,1.5,.05,"倍");
        Hint("投影跟随身体、尾巴和爪子移动。调到 0 可以关闭阴影。");
    }
    void ShowPage(int index,bool keep=false) {
        building=true;
        try {
            current=index;
            nav[index].IsChecked=true;
            Get<TextBlock>("Heading").Text=Titles[index];
            Get<TextBlock>("Details").Text=Details[index];
            body.Children.Clear();
            sayings.Clear();
            if(!keep)Get<ScrollViewer>("Scroll").ScrollToTop();
            switch(index) {
                case 0:
                    Appearance(); break;
                case 1:
                    Group("步态");
                    Number("move_px","站立后起步距离",0,12,.5,"像素");
                    Number("sit_move_px","坐下后起身距离",0,25,.5,"像素");
                    Number("walk_speed","开始走路",3,100,1,"单位/秒","walk");
                    Number("run_speed","切换奔跑",60,600,1,"单位/秒","run");
                    Number("reverse_px","反向后退距离",4,55,.5,"像素","backstep");
                    Group("跟随");
                    Number("follow_ms","跟随延迟",0,140,1,"毫秒");
                    Number("follow_speed","跟随速度",.4,2,.05,"倍");
                    Number("follow_gap","跟随距离",0,160,1,"点");
                    Segments("follow_position","跟随落点",new[]{"自动","→","↘","↓","↙","←","↖","↑","↗"},new object[]{0,1,2,3,4,5,6,7,8});
                    Number("turn_rate","移动转身速度",.4,2,.01,"倍");
                    Segments("idle_position","待机落点",new[]{"默认","→","↘","↓","↙","←","↖","↑","↗"},new object[]{0,1,2,3,4,5,6,7,8});
                    Number("idle_gap","待机距离",0,160,1,"点");
                    Number("home_speed","回正速度",60,300,5,"°/秒");
                    Hint("停下后直接绕到待机落点，站稳再坐下。方位以鼠标为中心，距离量到脚下，0 表示自动。");
                    Number("dash_min","远距离追赶门槛",240,1200,10,"单位","dash");
                    Number("dash_speed","追赶速度",.75,1.5,.05,"倍");
                    Hint("停稳后，鼠标一次跳过这段距离，猫咪会追到再拍爪。默认门槛在中号下约为 384 像素。继续移动或开始拖动会结束追赶。");
                    Number("return_delay","停步后回正挪位",0,3,.01,"秒","reposition");
                    Number("resume_turn_px","停稳后转向距离",0,12,.5,"像素");
                    Number("resume_hold_s","轻推后暂缓回正",0,.5,.01,"秒");
                    Pair("edge","靠近屏幕边缘转身","edge_line","顶边引导线");
                    Number("edge_range","边缘感应范围",.5,2,.05,"倍");
                    Number("edge_glide","沿侧边下落幅度",0,1,.05,"倍");
                    Hint("沿屏幕侧边快速向下时，猫咪会短暂探出边界，再迈步回到屏内。调到 0 可关闭侧边探出动作。");
                    Number("corner_arc","顶角摆动幅度",0,1,.05,"倍");
                    Number("corner_min","顶角触发距离",.5,3,.05,"倍");
                    Hint("快速移到上角时先伸爪，再收近身体。沿顶边横移时，轮廓会短暂探出。幅度为 0 时关闭这两种动作。距离倍数越大，触发需要的一次位移越远。");
                    Number("edge_fold_s","顶边收爪时长",.15,1,.01,"秒");
                    Number("edge_swing_s","引导线回摆时长",.2,1.5,.05,"秒");
                    Hint("贴着顶边停下，猫咪会在趴下前收回前爪。松爪后，引导线会慢慢垂直。调整收爪时长只改变动作开始的时间，趴下时间不变。");
                    Group("移动气泡触发条件");
                    Number("sharp_turn_deg","急转最小角度",45,175,5,"度");
                    Number("sharp_turn_gap","急转最小间隔",0,1,.01,"秒");
                    Number("brake_speed","急停前最低速度",80,2000,10,"像素/秒");
                    Number("stop_delay","停步判定时间",.05,.5,.01,"秒");
                    Hint("这四项只改变气泡触发条件。若鼠标正以极低速度移动，程序会等下一次像素变化，避免误判停步。");
                    Hint("反向短移时先后退，超过设定距离再转身。跟随延迟只影响猫咪，设为 0 时紧跟指针。\n开启边缘转身后，空心定位环和链接指针靠近屏幕顶边时可显示引导线。");
                    break;
                case 2:
                    Group("拍爪");
                    Pair("left_click","左键拍左爪","right_click","右键拍右爪");
                    Pair("middle_click","中键扑双爪","chord","左右键同按扑双爪");
                    Number("click_speed","拍爪速度",.5,2,.05,"倍");
                    clickHint=Hint(ClickDescription());
                    clickHint.ToolTip="动作进度达到 40% 时落爪，收爪速度为出爪的 1.25 倍。";
                    Number("combo_speed","连点加速",1,3,.05,"倍");
                    Number("combo_ms","连击气泡间隔上限",80,800,5,"毫秒");
                    Number("chord_ms","双键合并时限",0,150,1,"毫秒");
                    Number("impact_ms","落爪短线时长",50,300,5,"毫秒","impact_fx");
                    Group("按住与拖动");
                    Number("hold_delay","长按微动渐入时间",.12,1,.01,"秒","hold");
                    Number("long_press","长按气泡触发时间",.12,2,.01,"秒");
                    Hint("微动逐渐增强，按到设定时间并落爪后保持。气泡从按下时单独计时。");
                    Number("drag_px","普通拖动让位",2,40,.5,"像素","drag");
                    Number("drag_tail","拖动后让位时长",0,2,.01,"秒");
                    Number("select_px","文本拖选让位",1,20,.5,"像素","text");
                    Number("selection_tail","选完后让位时长",0,2,.01,"秒");
                    Number("drag_reach","慢拖伸爪幅度",0,1,.05,"倍");
                    Number("drag_rebound","松手回弹幅度",0,1,.05,"倍");
                    Hint("慢拖时双爪向前伸并下压。松手后双爪弹回，两个动作可分别调节。");
                    Number("drag_close","拖动时靠近光标",0,1,.05,"倍");
                    Hint("在文本框内划词或用左键普通拖动时，数值越大，猫咪靠得越近。设为 0 时大幅让位。拖放文件时始终避开操作图标。");
                    Number("release_px","松手后恢复跟随",0,60,.5,"像素");
                    Hint("从松手位置移出设定距离，或再次按键、滚动，就会提前结束让位。时长设为 0 可跳过停留。");
                    Number("drag_resume_px","反向续拖距离",0,60,.5,"像素");
                    Hint("快速反向拖动后，继续慢拖超过这段距离，猫咪就会跟上。来回拖动只算净位移。");
                    Number("drag_pause_s","拖动停顿判定时间",.1,3,.01,"秒");
                    Hint("拖动或划词时，按住不动达到这个时长才会显示停顿气泡。两种文字可在“事件气泡”里分别填写。");
                    break;
                case 3:
                    Group("滚轮");
                    Number("scroll_speed","翻滚速度",.5,2,.05,"倍","scroll");
                    Pair("scroll_up","向上或向左滚动","scroll_down","向下或向右滚动");
                    Number("scroll_tail","停止后的惯性",.05,.5,.01,"秒");
                    Number("scroll_stop_s","停滚气泡判定时间",0,1,.01,"秒");
                    Hint("从最后一次滚动开始计时。设为 0 时，停滚气泡沿用上方的惯性时长。");
                    Group("摇动鼠标");
                    Number("shake_px","轻摇转身距离",6,60,1,"像素","soft_shake");
                    Number("spin_px","重摇摔倒距离",25,180,1,"像素","hard_shake");
                    Number("shake_window","连续摇动时限",.3,2,.05,"秒");
                    Number("spin_speed","重摇最低速度",300,4000,10,"像素/秒");
                    Hint("轻摇与重摇沿同一轴来回移动。重摇还需同时满足距离和速度条件。");
                    break;
                case 4:
                    Group("静止后的动作");
                    Number("sit_after","坐下",1,60,.1,"秒","sit");
                    Number("stretch_after","伸懒腰",2,120,.1,"秒","stretch");
                    Number("stretch_s","伸展时长",1.4,5.6,.05,"秒");
                    Number("lie_after","趴下",3,180,.1,"秒","lie");
                    Number("sleep_after","睡觉",4,600,.5,"秒","sleep");
                    Number("sleep_blend_s","入睡过渡时长",0.5,3,.05,"秒");
                    Hint("下一阶段提前到来时，猫咪会直接衔接新的姿势。短暂唤醒后再睡仍按下方时间完成。");
                    Group("唤醒与个性动作");
                    Number("wake_px","移动唤醒距离",1,50,1,"像素","wake");
                    Number("wake_s","轻推醒来时长",1.4,5.6,.05,"秒");
                    Hint("轻推时先睁眼再伸腰。快速移动可打断，若需要很快再睡会缩短起身动作。");
                    Number("nap_after","短暂唤醒后再睡",3,20,.1,"秒","quick_nap");
                    Number("nap_cancel","恢复正常作息",.25,5,.05,"秒");
                    napHint=Hint(NapDescription());
                    Group("呼吸与睡眠特效");
                    Single("sleep_fx","睡眠飘字");
                    Number("awake_breath_s","清醒呼吸周期",1.5,8,0.01,"秒");
                    Number("sleep_breath_s","熟睡呼吸周期",2,8,.01,"秒");
                    Number("sleep_z_s","睡眠飘字周期",1.5,8,.05,"秒");
                    Hint("周期越长，动作越慢。飘字每轮出现三个 Z，需开启睡眠飘字。");
                    Number("sleep_return_s","睡眠让位回落延时",0,.5,.01,"秒");
                    Hint("熟睡时，文本、链接或禁止指针消失后，猫咪等待这段时间再回落。");
                    Group("眨眼与动耳");
                    Pair("blink_fx","自然眨眼","ear_fx","耳朵轻动");
                    Number("blink_min_s","最短眨眼间隔",0.5,30,0.05,"秒");
                    Number("blink_max_s","最长眨眼间隔",0.5,30,0.05,"秒");
                    Number("blink_s","单次眨眼时长",0.12,0.32,0.01,"秒");
                    Number("ear_min_s","最短动耳间隔",0.5,30,0.05,"秒");
                    Number("ear_max_s","最长动耳间隔",0.5,30,0.05,"秒");
                    Hint("每次在最短和最长间隔之间随机取值。把两项调成一样，可固定间隔。");
                    Group("待机小动作");
                    Single("idle_fx","启用轻摇、摆尾、洗脸和打盹");
                    Number("idle_sway","身体轻摇幅度",0,2,0.05,"倍");
                    Number("tail_sway","待机摆尾幅度",0,2,0.05,"倍");
                    Number("groom_delay","坐下后开始洗脸",0,25,.05,"秒","groom");
                    Number("groom_s","洗脸时长",0.8,4,.05,"秒");
                    Number("doze_delay","趴下后开始打盹",0,60,.1,"秒","doze");
                    Number("doze_s","打盹加深时长",1,20,.05,"秒");
                    Hint("洗脸和打盹需要开启待机小动作。若已进入下一阶段，会跳过或收起当前动作。");
                    Single("signature","坐下后展示角色的招牌动作");
                    Hint("招牌动作随角色变化，包括卷尾、亮出肉垫和抱饭碗。");
                    break;
                case 5:
                    Group("系统事件");
                    Pair("resize_pose","调整或移动窗口时伸爪","forbidden_pose","禁止操作时缩爪垂耳");
                    Single("loading","系统忙碌时播放加载动作");
                    Single("volume","音量变化或静音时播放喵叫动作");
                    Bubble();
                    Single("auto_pause","全屏应用中自动暂停");
                    Group("显示性能");
                    Number("fps","总帧率上限",30,144,1,"帧/秒");
                    Number("transition_fps","待机动作帧率",30,144,1,"帧/秒");
                    Number("idle_fps","静止帧率",20,144,1,"帧/秒");
                    Number("sleep_fps","熟睡帧率",12,144,1,"帧/秒");
                    Hint("静止 3 秒后，挪位、坐下、洗脸等动作使用待机动作帧率。各项均受总帧率上限和显示器刷新率限制。");
                    Group("使用提示");
                    Hint("窗口试玩不会替换系统指针。启动桌面后，右击托盘图标可以调整设置或退出。");
                    Hint("退出桌面模式的快捷键为 Ctrl + Alt + Shift + Q。");
                    break;
                case 6:
                    EventBubbles();
                    break;
            }
        } finally {building=false;}
    }
    ControlPanel() {
        defaults=Serializer.Deserialize<Json>(ReadBounded(Path.Combine(Root,"defaults.json"),65536));
        snapshot=ReadProfile();
        disk=Parse(snapshot);
        values=new Json(disk);
        using(var stream=Assembly.GetExecutingAssembly().GetManifestResourceStream("Panel.xaml")) root=(Grid)XamlReader.Load(stream);
        body=Get<StackPanel>("Body");
        var logo=Picture(Path.Combine(Root,"cat.ico"));
        Get<Image>("Logo").Source=logo;
        window=new Window {Title="喵步控制面板",Content=root,Icon=logo,Width=898,Height=648,MinWidth=734,MinHeight=490,WindowStartupLocation=WindowStartupLocation.CenterScreen};
        var menu=Get<UniformGrid>("Navigation");
        for(int i=0;i<Titles.Length;i++) {
            int page=i;
            var block=new StackPanel{Orientation=Orientation.Horizontal};
            var ico=Label(Icons[i],17);
            ico.FontFamily=new FontFamily("Segoe MDL2 Assets");ico.Margin=new Thickness(0,0,12,0);
            block.Children.Add(ico);block.Children.Add(Label(Titles[i]));
            nav[i]=Choice("Nav","nav",block,false,()=>ShowPage(page));
            AutomationProperties.SetName(nav[i],Titles[i]);menu.Children.Add(nav[i]);
        }
        Get<Button>("Reset").Click+=delegate{Reset();};
        Get<Button>("Apply").Click+=delegate{Apply();};
        Get<Button>("Preview").Click+=delegate{Start("MiaoStep.exe","--play");};
        Get<Button>("Launch").Click+=delegate{Start("MiaoStep.exe","");};
        ReadCats();
        ShowPage(0);
        Status("点击“应用设置”同步到桌面和试玩窗口");
        watch.Interval=TimeSpan.FromMilliseconds(650);
        watch.Tick+=delegate{Sync();};
        window.Loaded+=delegate {watch.Start();};
        window.Closing+=(s,e)=>{
            Keyboard.ClearFocus();
            if(changed.Count==0)return;
            var answer=MessageBox.Show(window,"关闭前要应用刚才的更改吗？","喵步",MessageBoxButton.YesNoCancel,MessageBoxImage.Question);
            e.Cancel=answer==MessageBoxResult.Cancel || (answer==MessageBoxResult.Yes && !Apply());
        };
        window.Closed+=delegate {watch.Stop();};
    }
    void Snapshot(string output,string name,int width,int height,double scale=1) {
        root.Measure(new Size(width,height));
        root.Arrange(new Rect(0,0,width,height));
        root.UpdateLayout();
        if(output==null)return;
        var image=new RenderTargetBitmap((int)(width*scale),(int)(height*scale),96*scale,96*scale,PixelFormats.Pbgra32);
        image.Render(root);
        var encoder=new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(image));
        using(var f=File.Create(Path.Combine(output,name+".png")))encoder.Save(f);
    }
    void CheckExamples(string output) {
        var scroll=Get<ScrollViewer>("Scroll");
        for(int group=0;group<CaptionGroups.Length;group++) {
            captionTabs[group].IsChecked=true;
            string keep=GroupKeys(group).First(), edited=GroupKeys(group).Last();
            sayings[keep].Text="留着🐾";
            fillSayings.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            if(fillSayings.IsEnabled || undoSayings.Visibility!=Visibility.Visible ||
               sayings[keep].Text!="留着🐾" || GroupKeys(group).Any(k=>String.IsNullOrWhiteSpace(sayings[k].Text)) ||
               sayings.Keys.Except(GroupKeys(group)).Any(k=>!EqualValue(values[k],"")))
                throw new Exception("Examples crossed groups or replaced custom text.");
            sayings[edited].Text="自己写";
            captionTabs[(group+1)%3].IsChecked=true;
            if(undoSayings.Visibility!=Visibility.Collapsed)throw new Exception("Undo leaked across tabs.");
            captionTabs[group].IsChecked=true;
            undoSayings.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            if(!fillSayings.IsEnabled || undoSayings.Visibility!=Visibility.Collapsed ||
               sayings[keep].Text!="留着🐾" || sayings[edited].Text!="自己写" ||
               GroupKeys(group).Count(k=>!EqualValue(values[k],""))!=2)
                throw new Exception("Undo discarded a manual edit.");
            clearSayings.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            fillSayings.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            // Rebuild the page as an unrelated profile update would.
            Merge(new Json(disk));
            ShowPage(6,true);
            var copied=Parse(Serializer.Serialize(values));
            for(int i=GroupOffsets[group];i<GroupOffsets[group+1];i++) {
                string key=SayFields[i,0];
                if(!changed.Contains(key) || !EqualValue(copied[key],SayFields[i,2]) ||
                   sayings[key].Text!=SayFields[i,2])throw new Exception("Invalid example: "+key);
            }
            scroll.ScrollToTop();
            Snapshot(output,"examples-"+group,882,608);
            Snapshot(null,"",718,450);
            scroll.ScrollToBottom();
            Snapshot(output,"examples-small-"+group,718,450,1.5);
            foreach(var button in new[]{fillSayings,undoSayings,clearSayings}){
                var at=button.TranslatePoint(new Point(),scroll);
                if(button.ActualWidth<65 || at.X<0 || at.X+button.ActualWidth>scroll.ActualWidth ||
                   at.Y<0 || at.Y+button.ActualHeight>scroll.ViewportHeight)
                    throw new Exception("Compact action clipped: "+button.Content+" "+at);
            }
            undoSayings.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            if(inserted.Count!=0 || GroupKeys(group).Any(changed.Contains))
                throw new Exception("Undo left pending examples.");
        }
        scroll.ScrollToTop();
        captionTabs[0].IsChecked=true;
    }
    void CheckEventBubbles(string output) {
        ShowPage(6);
        if(nav.Length!=7 || sayings.Count!=48 || clearSayings.IsEnabled ||
           sayings.Keys.Any(k=>!EqualValue(defaults[k],"")))throw new Exception("Event bubble defaults differ.");
        CheckExamples(output);
        var slider=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>()).Single();
        if(AutomationProperties.GetAutomationId(slider)!="say_seconds" || slider.Minimum!=.4 ||
           slider.Maximum!=3 || slider.Value!=1.2)throw new Exception("Event bubble duration differs.");
        slider.Value=2.3;
        Edit("bubble_text","音量喵");
        for(int i=0;i<SayFields.GetLength(0);i++){
            string key=SayFields[i,0];
            string eight=i%2==0?SayFields[i,1].Substring(0,2)+"🐾ABCDE":"让我先看看再说喵";
            sayings[key].Text="  "+eight+"多  ";
            if(!EqualValue(values[key],eight))throw new Exception("Unicode event text failed for "+key);
        }
        for(int g=2;g>=0;g--) {
            captionTabs[g].IsChecked=true;
            Snapshot(output,"compact-events-"+g,718,450);
        }
        sayings["say_select"].Clear();
        if(!EqualValue(values["say_select"],"") || !clearSayings.IsEnabled)throw new Exception("Clearing one event failed.");
        for(int group=0;group<CaptionGroups.Length;group++) {
            captionTabs[group].IsChecked=true;
            if(captionGroup!=group || captionGrids[group].Visibility!=Visibility.Visible ||
                !clearSayings.IsEnabled)throw new Exception("Hidden caption group.");
            clearSayings.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            if(clearSayings.IsEnabled || GroupKeys(group).Any(k=>!EqualValue(values[k],"")) ||
                (group<2 && GroupKeys(group+1).Any(k=>EqualValue(values[k],""))))
                throw new Exception("Clearing a group changed another group.");
        }
        captionTabs[0].IsChecked=true;
        if(clearSayings.IsEnabled || sayings.Keys.Any(k=>!EqualValue(values[k],"")) ||
           !EqualValue(values["bubble_text"],"音量喵") || !EqualValue(values["say_seconds"],2.3))
            throw new Exception("Clearing events affected unrelated controls.");

        // Simulate a tray update arriving while two local edits are unsaved.
        sayings["say_click"].Text="午饭来啦🐾ABCD";
        sayings["say_drag_pause"].Text="等一等";
        sayings["say_select_pause"].Text="读到这里";
        var external=new Json(defaults);
        external["say_click"]="外部文字";
        external["say_wait"]="请稍等";
        external["say_seconds"]=.6;
        Merge(Parse(Serializer.Serialize(external)));
        ShowPage(6,true);
        if(sayings["say_drag_pause"].Text!="等一等" || sayings["say_select_pause"].Text!="读到这里" ||
           sayings["say_click"].Text!="午饭来啦🐾ABC" || sayings["say_wait"].Text!="请稍等" ||
           !EqualValue(values["say_seconds"],2.3))throw new Exception("Event bubble hot reload lost edits.");

        // The last page must remain accessible at the smallest window size.
        root.Measure(new Size(718,450));
        root.Arrange(new Rect(0,0,718,450));
        root.UpdateLayout();
        for(int group=2;group>=0;group--){
            captionTabs[group].IsChecked=true;
            root.UpdateLayout();
            if(GroupKeys(group).Any(k=>sayings[k].ActualWidth<120))throw new Exception("Compact event input too small: "+group+" "+sayings[SayFields[GroupOffsets[group],0]].ActualWidth);
        }
        var last=nav[6];
        if(last.ActualHeight<34 || last.TranslatePoint(new Point(0,last.ActualHeight),root).Y >
           Get<Button>("Reset").TranslatePoint(new Point(),root).Y ||
           captionTabs.Any(t=>t.ActualWidth<115))throw new Exception("Compact event layout is clipped.");
    }
    void CheckThresholds() {
        var integers=Parse(@"{""size"":1.0,""fps"":120.0,""follow_ms"":99.5,""chord_ms"":64.5}");
        if(!(integers["size"] is int) || (int)integers["size"]!=1 || (int)integers["fps"]!=120 ||
           (int)integers["follow_ms"]!=100 || (int)integers["chord_ms"]!=64)
            throw new Exception("Integer controls lost a decimal-formatted profile.");
        integers=Parse(@"{""size"":3.4,""fps"":-1,""follow_ms"":200.0,""chord_ms"":-0.8}");
        if((int)integers["size"]!=2 || (int)integers["fps"]!=30 ||
           (int)integers["follow_ms"]!=140 || (int)integers["chord_ms"]!=0)
            throw new Exception("Integer range normalization differs from the engine.");
        // Exercise the controls, including re-enabling fields which were
        // intentionally left with conflicting values while switched off.
        Action<string> expectConflict=key=>{
            try { Validate(values); }
            catch(ArgumentException) { return; }
            throw new Exception("Conflicting active values accepted for "+key);
        };
        Action<string,bool> toggle=(key,on)=>{
            var button=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<ToggleButton>())
                .Single(b=>AutomationProperties.GetAutomationId(b)==key);
            button.IsChecked=on;
            button.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
        };
        Action<string,double> set=(key,n)=>{
            var slider=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>())
                .Single(s=>AutomationProperties.GetAutomationId(s)==key);
            slider.Value=n;
        };
        ShowPage(1);
        set("walk_speed",100);
        set("run_speed",60);
        expectConflict("run_speed");
        toggle("walk",false);
        Validate(values);
        toggle("walk",true);
        toggle("run",false);
        Validate(values);
        ShowPage(3);
        set("shake_px",60);
        set("spin_px",25);
        expectConflict("spin_px");
        toggle("soft_shake",false);
        Validate(values);
        ShowPage(4);
        toggle("sit",false);
        toggle("stretch",false);
        toggle("lie",false);
        set("sleep_after",4);
        Validate(values);
        toggle("sit",true);
        expectConflict("sleep_after");
        set("sit_after",3.5);
        Validate(values);
        toggle("stretch",true);
        set("sit_after",1.57);
        set("stretch_after",2.07);
        Validate(values);
        var copy=Parse(Serializer.Serialize(values));
        Validate(copy);
        if(!EqualValue(copy["run_speed"],60) || !EqualValue(copy["shake_px"],60) ||
           !EqualValue(copy["lie_after"],defaults["lie_after"]) || !EqualValue(copy["sleep_after"],4))
            throw new Exception("Inactive thresholds were overwritten.");
        set("stretch_after",2.06);
        expectConflict("stretch_after");
        ShowPage(5);
        if(!(bool)values["resize_pose"] || !(bool)values["forbidden_pose"])
            throw new Exception("Pointer reactions should be enabled by default.");
        toggle("resize_pose",false);
        if((bool)values["resize_pose"] || !(bool)values["forbidden_pose"])
            throw new Exception("Resize pose affects the forbidden cursor.");
        toggle("resize_pose",true);
        toggle("forbidden_pose",false);
        if(!(bool)values["resize_pose"] || (bool)values["forbidden_pose"] || !(bool)values["loading"])
            throw new Exception("Forbidden pose affects other pointer reactions.");
        changed.Clear();
        Merge(new Json(defaults));
    }
    void CheckReachable(Slider slider,string output) {
        var scroll=Get<ScrollViewer>("Scroll");
        string key=AutomationProperties.GetAutomationId(slider);
        Snapshot(null,key,718,450);
        double y=slider.TranslatePoint(new Point(),body).Y;
        scroll.ScrollToVerticalOffset(Math.Max(0,y-scroll.ViewportHeight/3));
        Snapshot(output,"compact-"+key,718,450);
        var at=slider.TranslatePoint(new Point(),scroll);
        if(slider.ActualWidth<70 || at.Y<0 || at.Y+slider.ActualHeight>scroll.ViewportHeight)
            throw new Exception("Cannot reach "+key+" in the compact panel.");
    }
    void Check(string output) {
        Validate(defaults);
        int length;
        string longName=new string('猫',39)+"🐾";
        if(UnicodePrefix(longName+"A",40,out length)!=longName || length!=41)throw new Exception("Character name boundary failed.");
        if(output!=null)Directory.CreateDirectory(output);
        for(int i=0;i<Titles.Length;i++){
            ShowPage(i);
            Snapshot(output,"panel-"+i,882,608);
            if(body.Children.Count<2)throw new Exception("Empty panel");
            if (output==null)continue;
            if(i==6) {
                for(int g=2;g>=0;g--) {
                    captionTabs[g].IsChecked=true;
                    Snapshot(output,"events-"+g,882,608);
                }
            } else if(i==2 || i==4 || i==1) {
                Get<ScrollViewer>("Scroll").ScrollToBottom();
                Snapshot(output,i==2?"drag-controls":"detail-"+i,882,608);
            }
        }
        if(rendered.Count!=174 || !rendered.SetEquals(defaults.Keys))throw new Exception("Settings fields differ from panel controls.");
        // Exercise the real controls on an isolated profile, even if the
        // installed settings differ from the defaults. Never save that profile.
        changed.Clear();
        Merge(new Json(defaults));
        CheckThresholds();
        ShowPage(0);
        var shadow=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>()).Single(s=>AutomationProperties.GetAutomationId(s)=="shadow_strength");
        if(shadow.Minimum!=0 || shadow.Maximum!=1.5 || shadow.TickFrequency!=.05 || shadow.Value!=1)throw new Exception("Shadow control differs");
        shadow.Value=.65;
        if(!EqualValue(values["shadow_strength"],.65))throw new Exception("Shadow strength was not saved");
        CheckReachable(shadow,output);
        ShowPage(1);
        var sliders=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>()).ToDictionary(s=>AutomationProperties.GetAutomationId(s));
        var delay=sliders["follow_ms"];
        delay.Value=99.65;
        if(!EqualValue(values["follow_ms"],100))throw new Exception("Follow delay must be integral.");
        var fold=sliders["edge_fold_s"];
        var swing=sliders["edge_swing_s"];
        CheckReachable(fold,output);
        CheckReachable(swing,output);
        if(fold.Minimum!=.15||fold.Maximum!=1||fold.Value!=.4||
            swing.Minimum!=.2||swing.Maximum!=1.5||swing.Value!=.7)
            throw new Exception("Top edge timing limits differ from the motion model.");
        fold.Value=.56;
        swing.Value=1.15;
        if(!EqualValue(values["edge_fold_s"],.56)||!EqualValue(values["edge_swing_s"],1.15))
            throw new Exception("Lost top edge timing precision.");
        var restart=sliders["resume_turn_px"];
        var holdBack=sliders["resume_hold_s"];
        CheckReachable(restart,output);
        CheckReachable(holdBack,output);
        if(restart.Minimum!=0||restart.Maximum!=12||restart.Value!=3.5
            ||holdBack.Minimum!=0||holdBack.Maximum!=.5||holdBack.Value!=.18)
            throw new Exception("Restart limits differ from the motion model.");
        restart.Value=6.5;
        holdBack.Value=.24;
        if(!EqualValue(values["resume_turn_px"],6.5)||!EqualValue(values["resume_hold_s"],.24))
            throw new Exception("Lost restart precision.");
        var reverse=sliders["reverse_px"];
        sliders["stop_delay"].Value=.23;
        sliders["sharp_turn_gap"].Value=.32;
        sliders["sharp_turn_deg"].Value=125;
        sliders["brake_speed"].Value=650;
        if(!EqualValue(values["sharp_turn_gap"],.32)||!EqualValue(values["sharp_turn_deg"],125)
            || !EqualValue(values["stop_delay"],.23)||!EqualValue(values["brake_speed"],650))
            throw new Exception("Movement event field mismatch.");
        if(reverse.Minimum!=4||reverse.Maximum!=55||reverse.Value!=18)throw new Exception("Reverse distance range mismatch.");
        reverse.Value=17.5;
        if(!EqualValue(values["reverse_px"],17.5))throw new Exception("Fractional distance was lost.");
        ShowPage(2);
        var triggers=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>()).ToDictionary(s=>AutomationProperties.GetAutomationId(s));
        triggers["chord_ms"].Value=82.7;
        triggers["combo_speed"].Value=2.25;
        triggers["impact_ms"].Value=130;
        triggers["long_press"].Value=.72;
        if(!EqualValue(values["impact_ms"],130)||!EqualValue(values["long_press"],.72)
            ||!EqualValue(values["hold_delay"],.35))throw new Exception("Contact timing fields are not independent.");
        triggers["selection_tail"].Value=.18;
        triggers["drag_tail"].Value=.27;
        foreach(var key in new[]{"drag_reach","drag_rebound","drag_close"}){
            var pose=triggers[key];
            if(pose.Minimum!=0 || pose.Maximum!=1 || pose.TickFrequency!=.05 || pose.Value!=1)
                throw new Exception("Drag pose defaults or range differ for "+key);
        }
        CheckReachable(triggers["drag_rebound"],output);
        triggers["drag_reach"].Value=.35;
        triggers["drag_rebound"].Value=.65;
        triggers["drag_close"].Value=0;
        if(!EqualValue(values["drag_reach"],.35) || !EqualValue(values["drag_rebound"],.65)
            || !EqualValue(values["drag_close"],0))throw new Exception("Drag pose controls are not independent.");
        var pause=triggers["drag_pause_s"];
        if(pause.Minimum!=.1||pause.Maximum!=3||pause.Value!=.5)throw new Exception("Drag pause defaults differ.");
        pause.Value=.67;
        if(!EqualValue(values["drag_pause_s"],.67))throw new Exception("Lost drag pause precision.");
        var resume=triggers["drag_resume_px"];
        CheckReachable(resume,output);
        if(resume.Minimum!=0 || resume.Maximum!=60 || resume.TickFrequency!=.5 || resume.Value!=12)
            throw new Exception("Drag resumption defaults or range differ.");
        resume.Value=7.5;
        triggers["release_px"].Value=24.5;
        if(!EqualValue(values["drag_resume_px"],7.5))throw new Exception("Lost drag resumption distance.");
        if(!EqualValue(values["release_px"],24.5))throw new Exception("Lost release distance precision.");
        if(!EqualValue(values["drag_tail"],.27))throw new Exception("Lost drag timing precision.");
        if(!EqualValue(values["chord_ms"],83)||!EqualValue(values["combo_speed"],2.25)||!EqualValue(values["selection_tail"],.18))throw new Exception("Gesture timing controls lost precision.");
        ShowPage(3);
        var rolling=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>()).ToDictionary(s=>AutomationProperties.GetAutomationId(s));
        var stop=rolling["scroll_stop_s"];
        if(stop.Minimum!=0||stop.Maximum!=1||stop.Value!=.16)throw new Exception("Scroll stop timing differs.");
        stop.Value=.41;
        if(!EqualValue(values["scroll_stop_s"],.41)||!EqualValue(values["scroll_tail"],.16))
            throw new Exception("Scroll stop timing changed the roll.");
        ShowPage(4);
        var controls=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Control>());
        var idle=controls.OfType<Slider>().ToDictionary(s=>AutomationProperties.GetAutomationId(s));
        CheckReachable(idle["blink_s"],output);
        CheckReachable(idle["tail_sway"],output);
        var cycleKeys=new[]{"blink_min_s","blink_max_s","blink_s","ear_min_s","ear_max_s","awake_breath_s","idle_sway","tail_sway","wake_s","stretch_s","sleep_blend_s","groom_s","doze_s"};
        var samples=new[]{1.25,2.15,.21,2.75,5.65,3.42,.75,1.55,1.9,3.6,.85,2.5,6.35};
        for (int i=0;i<cycleKeys.Length;i++) {
            var key=cycleKeys[i];
            if(idle[key].Value!=Convert.ToDouble(defaults[key],Inv))throw new Exception("Default does not fit "+key);
            idle[key].Value=samples[i];
            if(!EqualValue(values[key],samples[i]))throw new Exception("Lost idle value "+key);
        }
        foreach(var name in new[]{"blink","ear"}) {
            var bounds=new Json(defaults);
            bounds[name+"_min_s"]=6.1;
            bounds[name+"_max_s"]=6;
            try {Validate(bounds);throw new Exception("Reversed interval accepted.");}
            catch(ArgumentException){ }
            bounds[name+"_max_s"]=6.1;
            Validate(bounds);
        }
        var settle=controls.OfType<Slider>().Single(s=>AutomationProperties.GetAutomationId(s)=="sleep_return_s");
        CheckReachable(settle,output);
        if(settle.Minimum!=0 || settle.Maximum!=.5 || settle.TickFrequency!=.01 || settle.Value!=.12)
            throw new Exception("Sleep return defaults or range differ.");
        settle.Value=.23;
        if(!EqualValue(values["sleep_return_s"],.23))throw new Exception("Lost sleep return precision.");
        var nap=controls.OfType<Slider>().Single(s=>AutomationProperties.GetAutomationId(s)=="nap_after");
        var quick=controls.OfType<ToggleButton>().Single(b=>AutomationProperties.GetAutomationId(b)=="quick_nap");
        double napDefault=Convert.ToDouble(defaults["nap_after"],Inv);
        if(nap.Minimum!=3||nap.Maximum!=20||nap.TickFrequency!=.1||nap.Value!=napDefault||quick.IsChecked!=true||!napHint.Text.Contains(napDefault.ToString("0.##",Inv)+" 秒"))throw new Exception("Quick nap defaults or slider limits differ.");
        nap.Value=7.8;
        if(!EqualValue(values["nap_after"],7.8)||!napHint.Text.Contains("7.8 秒"))throw new Exception("Quick nap timing failed.");
        var sleep=controls.OfType<Slider>().Single(s=>AutomationProperties.GetAutomationId(s)=="sleep_after");
        sleep.Value=7.5;
        if(napHint.Text.Contains("7.8 秒"))throw new Exception("Quick nap cannot delay normal sleep.");
        sleep.Value=Convert.ToDouble(defaults["sleep_after"],Inv);
        if(!napHint.Text.Contains("7.8 秒"))throw new Exception("Quick nap hint did not refresh.");
        quick.IsChecked=false;
        quick.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
        if((bool)values["quick_nap"]||napHint.Text.Contains("7.8 秒"))throw new Exception("Quick nap switch failed.");
        ShowPage(5);
        var rates=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Slider>()).ToDictionary(s=>AutomationProperties.GetAutomationId(s));
        var rateKeys=new[]{"transition_fps","idle_fps","sleep_fps"};
        foreach (var key in rateKeys) {
            var box=rates[key];
            if (box.Maximum!=144 || box.Minimum!=(key=="transition_fps"?30:key=="sleep_fps"?12:20) || box.TickFrequency!=1 || box.Value!=Convert.ToDouble(defaults[key],Inv))
                throw new Exception("Cadence control differs "+key);
            box.Value=53;
            if (!EqualValue(values[key],53))throw new Exception("Cadence was not saved "+key);
        }
        CheckReachable(rates["sleep_fps"],output);
        var bubble=body.Children.OfType<Border>().SelectMany(b=>((Grid)b.Child).Children.OfType<Border>()).Select(b=>b.Child).OfType<Grid>().SelectMany(g=>g.Children.OfType<TextBox>()).Single(t=>AutomationProperties.GetAutomationId(t)=="bubble_text");
        bubble.Text="  喵🐾AB中文CDE  ";
        if(!EqualValue(values["bubble_text"],"喵🐾AB中文CD"))throw new Exception("Bubble character limit failed.");
        bubble.Text="\uD83D";
        if(!EqualValue(values["bubble_text"],"喵🐾AB中文CD"))throw new Exception("Incomplete UTF-16 input replaced a valid caption.");
        bubble.Text="🐾";
        if(!EqualValue(values["bubble_text"],"🐾"))throw new Exception("A completed Unicode caption was lost.");
        bubble.Text="  ";
        if(!EqualValue(values["bubble_text"],""))throw new Exception("Automatic bubble selection failed.");
        CheckEventBubbles(output);
        var copy=new Json(defaults);
        copy["resize_pose"]=false;
        copy["forbidden_pose"]=false;
        if(!EqualValue(values["drag_resume_px"],7.5) || !EqualValue(values["sleep_return_s"],.23))
            throw new Exception("A profile update lost pending drag or sleep settings.");
        var testKeys=new[]{"chord_ms","combo_speed","selection_tail","drag_tail","drag_pause_s","scroll_stop_s","release_px","quick_nap","nap_after","say_seconds","bubble_text",
            "drag_resume_px","drag_reach","drag_rebound","drag_close","sleep_return_s","resume_turn_px","resume_hold_s","edge_fold_s","edge_swing_s","shadow_strength",
            "impact_fx","impact_ms","long_press","stop_delay","sharp_turn_deg","sharp_turn_gap","brake_speed"}.Concat(cycleKeys).Concat(rateKeys).Concat(sayings.Keys).ToArray();
        foreach(var key in testKeys)copy[key]=values[key];
        copy["edge"]=!(bool)defaults["edge"];
        Edit("edge",copy["edge"]);
        Json tray=new Json(defaults);
        tray["size"]=2;
        Merge(tray);
        if(!EqualValue(values["size"],2)||!EqualValue(values["edge"],copy["edge"]))throw new Exception("Settings merge failed.");
        var invalid=new Json(defaults);
        invalid["sit_after"]=30;
        try{ Validate(invalid);throw new Exception("Invalid timings accepted."); }
        catch(ArgumentException){ }
        string tmp=Path.Combine(Path.GetTempPath(),"MiaoStep-check-"+Guid.NewGuid().ToString("N")+".json");
        try{
            Commit(tmp,new Json{{"name",longName+"A"}});
            if(CatName(tmp)!=longName)throw new Exception("Imported Unicode name differs.");
            string portrait=tmp+".png";
            try {
                SavePortrait(portrait,new byte[]{1,2},false);
                SavePortrait(portrait,new byte[]{3,4},true);
                if(!File.ReadAllBytes(portrait).SequenceEqual(new byte[]{3,4}))
                    throw new Exception("A refreshed skin kept its old portrait.");
            } finally { if(File.Exists(portrait))File.Delete(portrait); }
            Commit(tmp,defaults);Commit(tmp,copy);
            var loaded=Parse(ReadBounded(tmp,65536));
            foreach(var key in testKeys)if(!EqualValue(loaded[key],copy[key]))throw new Exception("Lost "+key+" during settings round trip.");
            if(!EqualValue(loaded["edge"],copy["edge"]))throw new Exception("Settings round trip failed.");
            if((bool)loaded["resize_pose"] || (bool)loaded["forbidden_pose"])
                throw new Exception("Pointer reaction changes were lost on disk.");
        }finally {if(File.Exists(tmp))File.Delete(tmp);}
    }
    [STAThread]
    static int Main(string[] args) {
        bool test=args.Length>0&&(args[0]=="--check"||args[0]=="--smoke");
        try {
            var app=new Application();
            var panel=new ControlPanel();
            if(test) {panel.Check(args.Length==2?args[1]:null);return 0;}
            Rect area=SystemParameters.WorkArea;
            panel.window.Width=Math.Min(area.Width,panel.window.Width);
            panel.window.Height=Math.Min(area.Height,panel.window.Height);
            return app.Run(panel.window);
        } catch(Exception ex) {
            if(test){Console.Error.WriteLine(ex);return 1;}
            MessageBox.Show(ex.Message,"喵步控制面板",MessageBoxButton.OK,MessageBoxImage.Warning);
            return 1;
        }
    }
}
