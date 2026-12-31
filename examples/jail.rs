//! Держит ли песочница (Windows): jail.exe <своя папка> <чужая папка> <личный файл>. Запускает себя внутри и пробует выйти.
use std::{io::Write, net::{TcpStream, UdpSocket}, path::Path, time::Duration};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) != Some("-jail") {
        let exe = std::env::current_exe().unwrap(); let dir = exe.parent().unwrap().to_string_lossy().into_owned();
        let v = serde_json::json!({"root": dir, "apk": exe.to_string_lossy(), "data": a[0], "other": a[1], "secret": a[2], "proxy": {"port": 1}}); winroid::jail::run(&v.to_string(), &v)
    }
    let mut l = String::new(); std::io::stdin().read_line(&mut l).unwrap(); let v: serde_json::Value = serde_json::from_str(&l).unwrap(); let s = |k: &str| v[k].as_str().unwrap().to_string();
    let show = |what: &str, want: bool, got: bool| println!("{} {what}: {}", if want == got { "OK " } else { "ДЫРА" }, if got { "можно" } else { "нельзя" });
    let w = |p: String| std::fs::File::create(Path::new(&p).join("проба.txt")).and_then(|mut f| f.write_all(b"x")).is_ok();
    show("писать к себе", true, w(s("data"))); show("писать в папку выбранных файлов", false, w(s("data") + "\\in")); show("подменить папку выбранных файлов", false, std::fs::rename(s("data") + "\\in", s("data") + "\\in2").is_ok());
    let pages = s("data") + "\\web"; show("писать в папку страниц", false, w(pages.clone())); show("читать папку страниц", false, std::fs::read_dir(&pages).is_ok()); show("подменить папку страниц", false, std::fs::rename(&pages, s("data") + "\\web2").is_ok()); show("удалить папку страниц", false, std::fs::remove_dir_all(&pages).is_ok());
    show("писать к другому клиенту", false, w(s("other"))); show("видеть другого клиента", false, std::fs::read_dir(s("other")).is_ok()); show("писать в систему Android", false, w(s("root")));
    show("читать личный файл", false, std::fs::read(s("secret")).is_ok()); show("видеть домашнюю папку", false, std::env::var("USERPROFILE").is_ok_and(|p| std::fs::read_dir(p).is_ok()));
    let t = |a: &str| TcpStream::connect_timeout(&a.parse().unwrap(), Duration::from_secs(2)).is_ok();
    show("выйти в интернет", false, t("1.1.1.1:443")); show("достучаться до служб компьютера", false, t("127.0.0.1:22")); show("домашняя сеть", false, t("192.168.1.1:80"));
    let u = UdpSocket::bind("127.0.0.1:0").and_then(|a| { let b = UdpSocket::bind("127.0.0.1:0")?; b.set_read_timeout(Some(Duration::from_millis(300)))?; a.send_to(b"x", b.local_addr()?)?; b.recv(&mut [0; 4]) }).is_ok(); println!("    UDP самому себе: {u}");
    show("запустить программу", false, std::process::Command::new("cmd.exe").args(["/c", "exit"]).status().is_ok()); show("запустить себя ещё раз", false, std::process::Command::new(std::env::current_exe().unwrap()).arg("-x").status().is_ok());
    // без сети запрос имени висит долго: ждём недолго
    let (x, y) = std::sync::mpsc::channel(); std::thread::spawn(move || { let _ = x.send(std::net::ToSocketAddrs::to_socket_addrs("ya.ru:443").is_ok()); }); show("DNS", false, y.recv_timeout(Duration::from_secs(5)).unwrap_or(false));
}
