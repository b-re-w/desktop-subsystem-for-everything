namespace Dsx.Setup
{
    /// <summary>What DSL's setup says that no other subsystem's does, in the order of languages that the shared
    /// part of this class gives. Linux, DSL, the product's name and the commands are the same in every
    /// language. The installer for macOS reads some of these too (../../macos/pages.py).</summary>
    internal static partial class Text
    {
        public const string Title = "Desktop Subsystem for Linux";
        public const string WinFspNotice = "WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos";
        public const string WinFspUrl = "https://github.com/winfsp/winfsp";

        /// <summary>The commands that the texts show as code.</summary>
        public static readonly string[] Commands = { "dsl shell", "dsl install", "dsl list" };

        /// <summary>What setup installs, and what it downloads after that.</summary>
        public static string InstallText => Pick(
            "Run Linux and its apps in windows of your own desktop. Setup installs DSL, then downloads Ubuntu from Canonical (about 250 MB) for you.",
            "Linux와 Linux 앱을 내 데스크톱의 창으로 실행합니다. 설치 프로그램이 DSL을 설치한 다음 Canonical에서 Ubuntu(약 250MB)를 내려받습니다.",
            "Linux とそのアプリを、お使いのデスクトップのウィンドウで実行します。DSL をインストールしたあと、Canonical から Ubuntu (約 250 MB) をダウンロードします。",
            "在你自己的桌面窗口中运行 Linux 及其应用。安装程序会先安装 DSL，然后从 Canonical 下载 Ubuntu（约 250 MB）。",
            "在您自己的桌面視窗中執行 Linux 及其應用程式。安裝程式會先安裝 DSL，然後從 Canonical 下載 Ubuntu（約 250 MB）。",
            "Ejecute Linux y sus aplicaciones en ventanas de su propio escritorio. El programa instala DSL y después descarga Ubuntu de Canonical (unos 250 MB).",
            "Exécutez Linux et ses applications dans des fenêtres de votre bureau. Le programme installe DSL, puis télécharge Ubuntu depuis Canonical (environ 250 Mo).",
            "Führen Sie Linux und seine Apps in Fenstern Ihres eigenen Desktops aus. Setup installiert DSL und lädt danach Ubuntu von Canonical herunter (etwa 250 MB).",
            "Execute o Linux e seus aplicativos em janelas da sua própria área de trabalho. O programa instala o DSL e depois baixa o Ubuntu da Canonical (cerca de 250 MB).",
            "Запускайте Linux и его приложения в окнах своего рабочего стола. Программа установит DSL, а затем загрузит Ubuntu с сайта Canonical (около 250 МБ).",
            "Esegui Linux e le sue app in finestre del tuo desktop. Il programma installa DSL, poi scarica Ubuntu da Canonical (circa 250 MB).",
            "Chạy Linux và các ứng dụng của nó trong cửa sổ trên màn hình của bạn. Trình cài đặt sẽ cài DSL, sau đó tải Ubuntu từ Canonical (khoảng 250 MB).",
            "Jalankan Linux dan aplikasinya dalam jendela di desktop Anda sendiri. Penyiapan memasang DSL, lalu mengunduh Ubuntu dari Canonical (sekitar 250 MB).",
            "Linux'u ve uygulamalarını kendi masaüstünüzün pencerelerinde çalıştırın. Kurulum DSL'i yükler, ardından Canonical'dan Ubuntu'yu indirir (yaklaşık 250 MB).");

        /// <summary>After the name of the licence.</summary>
        public static string LegalAfter => Pick(
            ". DSL is an independent open-source project, not affiliated with or endorsed by Microsoft or Canonical. Linux is a registered trademark of Linus Torvalds, and Ubuntu of Canonical Ltd.",
            "에 동의하는 것으로 봅니다. DSL은 독립적인 오픈 소스 프로젝트이며, Microsoft나 Canonical과 제휴하거나 그 보증을 받지 않습니다. Linux는 Linus Torvalds의, Ubuntu는 Canonical Ltd.의 등록 상표입니다.",
            " に同意したことになります。DSL は独立したオープンソース プロジェクトで、Microsoft および Canonical とは提携しておらず、承認も受けていません。Linux は Linus Torvalds の、Ubuntu は Canonical Ltd. の登録商標です。",
            "。DSL 是一个独立的开源项目，与 Microsoft 或 Canonical 没有关联，也未获得二者的认可。Linux 是 Linus Torvalds 的注册商标，Ubuntu 是 Canonical Ltd. 的注册商标。",
            "。DSL 是獨立的開放原始碼專案，與 Microsoft 或 Canonical 沒有任何關聯，也未獲得其背書。Linux 是 Linus Torvalds 的註冊商標，Ubuntu 是 Canonical Ltd. 的註冊商標。",
            ". DSL es un proyecto independiente de código abierto, no afiliado a Microsoft ni a Canonical ni respaldado por ellos. Linux es una marca registrada de Linus Torvalds, y Ubuntu, de Canonical Ltd.",
            ". DSL est un projet open source indépendant, ni affilié à Microsoft ou à Canonical, ni approuvé par eux. Linux est une marque déposée de Linus Torvalds, et Ubuntu de Canonical Ltd.",
            " zu. DSL ist ein unabhängiges Open-Source-Projekt, das mit Microsoft oder Canonical weder verbunden ist noch von ihnen unterstützt wird. Linux ist eine eingetragene Marke von Linus Torvalds, Ubuntu eine von Canonical Ltd.",
            ". O DSL é um projeto de código aberto independente, não afiliado à Microsoft nem à Canonical, nem endossado por elas. Linux é uma marca registrada de Linus Torvalds, e Ubuntu, da Canonical Ltd.",
            ". DSL является независимым проектом с открытым исходным кодом, не связан с Microsoft или Canonical и не одобрен ими. Linux является зарегистрированным товарным знаком Линуса Торвальдса, Ubuntu принадлежит Canonical Ltd.",
            ". DSL è un progetto open source indipendente, non affiliato a Microsoft o Canonical né approvato da loro. Linux è un marchio registrato di Linus Torvalds, e Ubuntu di Canonical Ltd.",
            ". DSL là một dự án mã nguồn mở độc lập, không liên kết với Microsoft hay Canonical và không được họ xác nhận. Linux là nhãn hiệu đã đăng ký của Linus Torvalds, Ubuntu là của Canonical Ltd.",
            ". DSL adalah proyek sumber terbuka yang independen, tidak berafiliasi dengan dan tidak didukung oleh Microsoft maupun Canonical. Linux adalah merek dagang terdaftar milik Linus Torvalds, dan Ubuntu milik Canonical Ltd.",
            "'ı kabul etmiş olursunuz. DSL bağımsız bir açık kaynak projesidir; Microsoft veya Canonical ile bağlantılı değildir ve onlar tarafından onaylanmamıştır. Linux, Linus Torvalds'ın, Ubuntu ise Canonical Ltd.'nin tescilli markasıdır.");

        /// <summary>Before the notice of WinFsp, which its licence asks for as it is.</summary>
        public static string WinFspBefore => Pick(
            "Setup also installs ",
            "함께 설치하는 프로그램: ",
            "次のソフトウェアも一緒にインストールされます: ",
            "同时安装：",
            "同時安裝：",
            "También se instala ",
            "Installe aussi ",
            "Setup installiert außerdem ",
            "Também instala ",
            "Также устанавливается ",
            "Installa anche ",
            "Đồng thời cài đặt ",
            "Juga memasang ",
            "Ayrıca şunu yükler: ");

        /// <summary>The first words when DSL is installed.</summary>
        public static string ModifyText => Pick(
            "Desktop Subsystem for Linux is installed. Repair puts back missing or damaged files. Uninstall removes DSL for every user of this computer.",
            "Desktop Subsystem for Linux가 설치되어 있습니다. 복구하면 없어지거나 손상된 파일을 되돌립니다. 제거하면 이 컴퓨터의 모든 사용자에게서 DSL을 지웁니다.",
            "Desktop Subsystem for Linux はインストールされています。修復すると、なくなったファイルや壊れたファイルを元に戻します。アンインストールすると、このコンピューターのすべてのユーザーから DSL を削除します。",
            "Desktop Subsystem for Linux 已安装。修复会恢复缺失或损坏的文件。卸载会为这台计算机的所有用户删除 DSL。",
            "Desktop Subsystem for Linux 已安裝。修復會還原遺失或損毀的檔案。解除安裝會為這台電腦的所有使用者移除 DSL。",
            "Desktop Subsystem for Linux está instalado. Reparar repone los archivos que faltan o están dañados. Desinstalar quita DSL para todos los usuarios de este equipo.",
            "Desktop Subsystem for Linux est installé. Réparer remet les fichiers manquants ou endommagés. Désinstaller supprime DSL pour tous les utilisateurs de cet ordinateur.",
            "Desktop Subsystem for Linux ist installiert. Reparieren stellt fehlende oder beschädigte Dateien wieder her. Deinstallieren entfernt DSL für alle Benutzer dieses Computers.",
            "O Desktop Subsystem for Linux está instalado. Reparar repõe arquivos ausentes ou danificados. Desinstalar remove o DSL para todos os usuários deste computador.",
            "Desktop Subsystem for Linux установлен. Восстановление возвращает недостающие или поврежденные файлы. Удаление убирает DSL для всех пользователей этого компьютера.",
            "Desktop Subsystem for Linux è installato. Ripara ripristina i file mancanti o danneggiati. Disinstalla rimuove DSL per tutti gli utenti di questo computer.",
            "Desktop Subsystem for Linux đã được cài đặt. Sửa chữa sẽ khôi phục các tệp bị thiếu hoặc hỏng. Gỡ cài đặt sẽ xóa DSL đối với mọi người dùng của máy tính này.",
            "Desktop Subsystem for Linux sudah terpasang. Perbaiki mengembalikan file yang hilang atau rusak. Copot pemasangan menghapus DSL untuk semua pengguna komputer ini.",
            "Desktop Subsystem for Linux yüklü. Onar, eksik veya hasarlı dosyaları geri getirir. Kaldır, DSL'i bu bilgisayarın tüm kullanıcıları için kaldırır.");

        /// <summary>What a removal leaves, where, and how it goes too. {0} is the folder.</summary>
        public static string DistributionsStay => Pick(
            "Uninstalling keeps your Linux distributions in {0}. To delete one, first run dsl remove <name> in a terminal; dsl list shows the names.",
            "제거해도 Linux 배포판은 {0}에 남습니다. 배포판까지 지우려면 먼저 터미널에서 dsl remove <이름>을 실행하세요. 이름은 dsl list로 볼 수 있습니다.",
            "アンインストールしても、Linux ディストリビューションは {0} に残ります。削除するには、先にターミナルで dsl remove <名前> を実行してください。名前は dsl list で確認できます。",
            "卸载后，你的 Linux 发行版会保留在 {0} 中。如要删除，请先在终端中运行 dsl remove <名称>；名称可用 dsl list 查看。",
            "解除安裝後，您的 Linux 發行版會保留在 {0} 中。如要刪除，請先在終端機中執行 dsl remove <名稱>；名稱可用 dsl list 查看。",
            "Al desinstalar, sus distribuciones de Linux se conservan en {0}. Para borrar una, ejecute antes dsl remove <nombre> en un terminal; dsl list muestra los nombres.",
            "La désinstallation conserve vos distributions Linux dans {0}. Pour en supprimer une, exécutez d'abord dsl remove <nom> dans un terminal ; dsl list affiche les noms.",
            "Beim Deinstallieren bleiben Ihre Linux-Distributionen in {0}. Um eine zu löschen, führen Sie vorher dsl remove <Name> in einem Terminal aus; dsl list zeigt die Namen.",
            "A desinstalação mantém suas distribuições Linux em {0}. Para excluir uma, execute antes dsl remove <nome> em um terminal; dsl list mostra os nomes.",
            "При удалении ваши дистрибутивы Linux остаются в {0}. Чтобы удалить дистрибутив, сначала выполните в терминале dsl remove <имя>; имена показывает dsl list.",
            "La disinstallazione conserva le tue distribuzioni Linux in {0}. Per eliminarne una, esegui prima dsl remove <nome> in un terminale; dsl list mostra i nomi.",
            "Khi gỡ cài đặt, các bản phân phối Linux của bạn vẫn được giữ trong {0}. Để xóa, trước tiên hãy chạy dsl remove <tên> trong terminal; dsl list hiển thị các tên.",
            "Saat dicopot, distribusi Linux Anda tetap disimpan di {0}. Untuk menghapusnya, jalankan dulu dsl remove <nama> di terminal; dsl list menampilkan namanya.",
            "Kaldırma işlemi Linux dağıtımlarınızı {0} içinde tutar. Birini silmek için önce bir terminalde dsl remove <ad> komutunu çalıştırın; adları dsl list gösterir.");

        /// <summary>After a removal. {0} is the folder of the distributions.</summary>
        public static string UninstalledText => Pick(
            "Your Linux distributions are kept in {0}. Installing DSL again brings them back; deleting that folder deletes them.",
            "Linux 배포판은 {0}에 남아 있습니다. DSL을 다시 설치하면 그대로 쓸 수 있고, 그 폴더를 지우면 배포판도 지워집니다.",
            "Linux ディストリビューションは {0} に残っています。DSL を再インストールするとまた使えます。このフォルダーを削除すると、ディストリビューションも削除されます。",
            "你的 Linux 发行版保留在 {0} 中。重新安装 DSL 后即可继续使用；删除该文件夹会同时删除它们。",
            "您的 Linux 發行版保留在 {0} 中。重新安裝 DSL 後即可繼續使用；刪除該資料夾會一併刪除它們。",
            "Sus distribuciones de Linux se conservan en {0}. Si vuelve a instalar DSL, las recupera; si borra esa carpeta, se borran.",
            "Vos distributions Linux sont conservées dans {0}. Réinstaller DSL les fait revenir ; supprimer ce dossier les supprime.",
            "Ihre Linux-Distributionen bleiben in {0}. Wenn Sie DSL erneut installieren, sind sie wieder da; mit dem Ordner werden auch sie gelöscht.",
            "Suas distribuições Linux são mantidas em {0}. Instalar o DSL de novo as traz de volta; excluir essa pasta as exclui.",
            "Ваши дистрибутивы Linux сохранены в {0}. После повторной установки DSL они снова доступны; удаление этой папки удалит и их.",
            "Le tue distribuzioni Linux sono conservate in {0}. Reinstallando DSL le ritrovi; eliminando quella cartella le elimini.",
            "Các bản phân phối Linux của bạn được giữ trong {0}. Cài lại DSL sẽ dùng lại được chúng; xóa thư mục đó sẽ xóa chúng.",
            "Distribusi Linux Anda tetap disimpan di {0}. Memasang DSL lagi akan mengembalikannya; menghapus folder itu akan menghapusnya.",
            "Linux dağıtımlarınız {0} içinde duruyor. DSL'i yeniden yüklerseniz geri gelirler; bu klasörü silerseniz onlar da silinir.");

        /// <summary>After an installation or a repair, when the user has a distribution.</summary>
        public static string ReadyText => Pick(
            "DSL is ready. Type dsl shell in a terminal to open your Linux.",
            "DSL을 쓸 준비가 되었습니다. 터미널에서 dsl shell을 입력하면 Linux가 열립니다.",
            "DSL の準備ができました。ターミナルで dsl shell と入力すると Linux が開きます。",
            "DSL 已准备就绪。在终端中输入 dsl shell 即可打开你的 Linux。",
            "DSL 已準備就緒。在終端機中輸入 dsl shell 即可開啟您的 Linux。",
            "DSL está listo. Escriba dsl shell en un terminal para abrir su Linux.",
            "DSL est prêt. Tapez dsl shell dans un terminal pour ouvrir votre Linux.",
            "DSL ist bereit. Geben Sie dsl shell in einem Terminal ein, um Ihr Linux zu öffnen.",
            "O DSL está pronto. Digite dsl shell em um terminal para abrir o seu Linux.",
            "DSL готов. Введите dsl shell в терминале, чтобы открыть Linux.",
            "DSL è pronto. Digita dsl shell in un terminale per aprire il tuo Linux.",
            "DSL đã sẵn sàng. Gõ dsl shell trong terminal để mở Linux của bạn.",
            "DSL siap digunakan. Ketik dsl shell di terminal untuk membuka Linux Anda.",
            "DSL hazır. Linux'unuzu açmak için bir terminalde dsl shell yazın.");

        /// <summary>After an installation that the settings app follows once the computer has restarted.</summary>
        public static string SettingsAfterRestart => Pick(
            "DSX Settings opens when you sign in after the restart. You install and set up your systems there.",
            "다시 시작한 뒤 로그인하면 DSX 설정이 열립니다. 시스템은 거기에서 설치하고 설정합니다.",
            "再起動後にサインインすると DSX Settings が開きます。システムのインストールと設定はそこで行います。",
            "重启并登录后会打开 DSX Settings。请在其中安装和设置系统。",
            "重新啟動並登入後會開啟 DSX Settings。請在其中安裝和設定系統。",
            "DSX Settings se abre al iniciar sesión después del reinicio. Allí se instalan y se configuran los sistemas.",
            "DSX Settings s'ouvre lorsque vous vous connectez après le redémarrage. C'est là que vous installez et réglez vos systèmes.",
            "Nach dem Neustart öffnet sich DSX Settings, sobald Sie sich anmelden. Dort installieren und konfigurieren Sie Ihre Systeme.",
            "O DSX Settings é aberto quando você entra após a reinicialização. É nele que você instala e configura seus sistemas.",
            "DSX Settings откроется, когда вы войдёте в систему после перезагрузки. Там устанавливают и настраивают системы.",
            "DSX Settings si apre quando accedi dopo il riavvio. Lì si installano e si configurano i sistemi.",
            "DSX Settings sẽ mở ra khi bạn đăng nhập sau khi khởi động lại. Bạn cài đặt và thiết lập các hệ thống tại đó.",
            "DSX Settings terbuka saat Anda masuk setelah komputer dimulai ulang. Di sana Anda memasang dan mengatur sistem.",
            "Yeniden başlattıktan sonra oturum açtığınızda DSX Settings açılır. Sistemlerinizi orada yükler ve ayarlarsınız.");

        /// <summary>After an installation that the settings app follows.</summary>
        public static string SettingsNext => Pick(
            "DSX Settings opens when you close this window. You install and set up your systems there.",
            "이 창을 닫으면 DSX 설정이 열립니다. 시스템은 거기에서 설치하고 설정합니다.",
            "このウィンドウを閉じると DSX Settings が開きます。システムのインストールと設定はそこで行います。",
            "关闭此窗口后会打开 DSX Settings。请在其中安装和设置系统。",
            "關閉此視窗後會開啟 DSX Settings。請在其中安裝和設定系統。",
            "Al cerrar esta ventana se abre DSX Settings, donde se instalan y se configuran los sistemas.",
            "DSX Settings s'ouvre lorsque vous fermez cette fenêtre. C'est là que vous installez et réglez vos systèmes.",
            "Wenn Sie dieses Fenster schließen, öffnet sich DSX Settings. Dort installieren und konfigurieren Sie Ihre Systeme.",
            "Ao fechar esta janela, o DSX Settings é aberto. É nele que você instala e configura seus sistemas.",
            "Когда вы закроете это окно, откроется DSX Settings. Там устанавливают и настраивают системы.",
            "Alla chiusura di questa finestra si apre DSX Settings, dove si installano e si configurano i sistemi.",
            "Khi bạn đóng cửa sổ này, DSX Settings sẽ mở ra. Bạn cài đặt và thiết lập các hệ thống tại đó.",
            "DSX Settings terbuka saat Anda menutup jendela ini. Di sana Anda memasang dan mengatur sistem.",
            "Bu pencereyi kapattığınızda DSX Settings açılır. Sistemlerinizi orada yükler ve ayarlarsınız.");

        /// <summary>After an installation that left the user without a distribution.</summary>
        public static string NoDistributionText => Pick(
            "DSL is installed. To add Ubuntu, type dsl install in a terminal.",
            "DSL을 설치했습니다. Ubuntu를 추가하려면 터미널에서 dsl install을 입력하세요.",
            "DSL をインストールしました。Ubuntu を追加するには、ターミナルで dsl install と入力してください。",
            "DSL 已安装。要添加 Ubuntu，请在终端中输入 dsl install。",
            "DSL 已安裝。若要新增 Ubuntu，請在終端機中輸入 dsl install。",
            "DSL está instalado. Para añadir Ubuntu, escriba dsl install en un terminal.",
            "DSL est installé. Pour ajouter Ubuntu, tapez dsl install dans un terminal.",
            "DSL ist installiert. Um Ubuntu hinzuzufügen, geben Sie dsl install in einem Terminal ein.",
            "O DSL está instalado. Para adicionar o Ubuntu, digite dsl install em um terminal.",
            "DSL установлен. Чтобы добавить Ubuntu, введите dsl install в терминале.",
            "DSL è installato. Per aggiungere Ubuntu, digita dsl install in un terminale.",
            "DSL đã được cài đặt. Để thêm Ubuntu, hãy gõ dsl install trong terminal.",
            "DSL sudah terpasang. Untuk menambahkan Ubuntu, ketik dsl install di terminal.",
            "DSL yüklendi. Ubuntu eklemek için bir terminalde dsl install yazın.");

        /// <summary>While Ubuntu is downloaded and put on its disk.</summary>
        public static string ProgressUbuntu => Pick(
            "Installing Ubuntu",
            "Ubuntu를 설치하는 중",
            "Ubuntu をインストールしています",
            "正在安装 Ubuntu",
            "正在安裝 Ubuntu",
            "Instalando Ubuntu",
            "Installation d'Ubuntu",
            "Ubuntu wird installiert",
            "Instalando o Ubuntu",
            "Установка Ubuntu",
            "Installazione di Ubuntu",
            "Đang cài đặt Ubuntu",
            "Memasang Ubuntu",
            "Ubuntu yükleniyor");

        /// <summary>Where it comes from.</summary>
        public static string ProgressUbuntuDetail => Pick(
            "Downloading it from Canonical and putting it on its disk…",
            "Canonical에서 내려받아 디스크에 담는 중…",
            "Canonical からダウンロードして、ディスクに書き込んでいます…",
            "正在从 Canonical 下载并写入其磁盘…",
            "正在從 Canonical 下載並寫入其磁碟…",
            "Descargándolo de Canonical y poniéndolo en su disco…",
            "Téléchargement depuis Canonical et copie sur son disque…",
            "Wird von Canonical heruntergeladen und auf seinen Datenträger geschrieben…",
            "Baixando da Canonical e gravando em seu disco…",
            "Загрузка с сайта Canonical и запись на диск…",
            "Download da Canonical e scrittura sul suo disco…",
            "Đang tải từ Canonical và ghi vào ổ đĩa…",
            "Mengunduh dari Canonical dan menuliskannya ke disk…",
            "Canonical'dan indiriliyor ve diskine yazılıyor…");

        /// <summary>Ubuntu is installed.</summary>
        public static string UbuntuReady => Pick(
            "Ubuntu is ready",
            "Ubuntu를 쓸 준비가 되었습니다",
            "Ubuntu の準備ができました",
            "Ubuntu 已准备就绪",
            "Ubuntu 已準備就緒",
            "Ubuntu está listo",
            "Ubuntu est prêt",
            "Ubuntu ist bereit",
            "O Ubuntu está pronto",
            "Ubuntu готов",
            "Ubuntu è pronto",
            "Ubuntu đã sẵn sàng",
            "Ubuntu siap digunakan",
            "Ubuntu hazır");

        /// <summary>DSL is installed and Ubuntu is not.</summary>
        public static string UbuntuFailed => Pick(
            "DSL is installed, but Ubuntu is not",
            "DSL은 설치했지만 Ubuntu는 설치하지 못했습니다",
            "DSL はインストールされましたが、Ubuntu はインストールされていません",
            "DSL 已安装，但 Ubuntu 未安装",
            "DSL 已安裝，但 Ubuntu 未安裝",
            "DSL está instalado, pero Ubuntu no",
            "DSL est installé, mais pas Ubuntu",
            "DSL ist installiert, Ubuntu jedoch nicht",
            "O DSL está instalado, mas o Ubuntu não",
            "DSL установлен, а Ubuntu нет",
            "DSL è installato, ma Ubuntu no",
            "DSL đã được cài đặt, nhưng Ubuntu thì chưa",
            "DSL sudah terpasang, tetapi Ubuntu belum",
            "DSL yüklendi, ancak Ubuntu yüklenmedi");

        /// <summary>Opens a shell in Ubuntu.</summary>
        public static string OpenUbuntuButton => Pick(
            "Open Ubuntu",
            "Ubuntu 열기",
            "Ubuntu を開く",
            "打开 Ubuntu",
            "開啟 Ubuntu",
            "Abrir Ubuntu",
            "Ouvrir Ubuntu",
            "Ubuntu öffnen",
            "Abrir o Ubuntu",
            "Открыть Ubuntu",
            "Apri Ubuntu",
            "Mở Ubuntu",
            "Buka Ubuntu",
            "Ubuntu'yu aç");

        /// <summary>Asked when a distribution takes longer to shut down than it may.</summary>
        public static string EndNow => Pick(
            "Linux is still shutting down. End it now? What its programs have not saved is lost.\n\nYes: end it now.\nNo: wait longer.\nCancel: leave DSL as it is.",
            "Linux가 아직 종료되는 중입니다. 지금 끝낼까요? 그 안의 프로그램이 저장하지 않은 내용은 사라집니다.\n\n예: 지금 끝냅니다.\n아니요: 더 기다립니다.\n취소: DSL을 지금 그대로 둡니다.",
            "Linux はまだシャットダウン中です。今すぐ終了しますか? 中のプログラムが保存していない内容は失われます。\n\nはい: 今すぐ終了します。\nいいえ: もう少し待ちます。\nキャンセル: DSL を今のままにします。",
            "Linux 仍在关机。要立即结束它吗？其中的程序尚未保存的内容将会丢失。\n\n是：立即结束。\n否：继续等待。\n取消：保持 DSL 不变。",
            "Linux 仍在關機。要立即結束它嗎？其中的程式尚未儲存的內容將會遺失。\n\n是：立即結束。\n否：繼續等待。\n取消：保持 DSL 不變。",
            "Linux todavía se está apagando. ¿Terminarlo ahora? Se perderá lo que sus programas no hayan guardado.\n\nSí: terminarlo ahora.\nNo: esperar más.\nCancelar: dejar DSL como está.",
            "Linux est encore en train de s'arrêter. L'interrompre maintenant ? Ce que ses programmes n'ont pas enregistré sera perdu.\n\nOui : l'interrompre maintenant.\nNon : attendre encore.\nAnnuler : laisser DSL tel quel.",
            "Linux wird noch heruntergefahren. Jetzt beenden? Was seine Programme nicht gespeichert haben, geht verloren.\n\nJa: jetzt beenden.\nNein: länger warten.\nAbbrechen: DSL so lassen, wie es ist.",
            "O Linux ainda está sendo desligado. Encerrá-lo agora? O que os programas dele não salvaram será perdido.\n\nSim: encerrar agora.\nNão: esperar mais.\nCancelar: deixar o DSL como está.",
            "Linux еще завершает работу. Завершить его сейчас? Все, что не сохранили его программы, будет потеряно.\n\nДа: завершить сейчас.\nНет: подождать еще.\nОтмена: оставить DSL как есть.",
            "Linux si sta ancora arrestando. Terminarlo ora? Ciò che i suoi programmi non hanno salvato andrà perso.\n\nSì: terminarlo ora.\nNo: attendere ancora.\nAnnulla: lasciare DSL così com'è.",
            "Linux vẫn đang tắt. Kết thúc ngay bây giờ? Những gì các chương trình của nó chưa lưu sẽ bị mất.\n\nCó: kết thúc ngay.\nKhông: chờ thêm.\nHủy: giữ nguyên DSL.",
            "Linux masih dimatikan. Akhiri sekarang? Apa yang belum disimpan programnya akan hilang.\n\nYa: akhiri sekarang.\nTidak: tunggu lebih lama.\nBatal: biarkan DSL seperti semula.",
            "Linux hâlâ kapanıyor. Şimdi sonlandırılsın mı? Programlarının kaydetmedikleri kaybolur.\n\nEvet: şimdi sonlandır.\nHayır: daha fazla bekle.\nİptal: DSL'i olduğu gibi bırak.");

        /// <summary>Before the list of what keeps DSL from running.</summary>
        public static string VirtualizationIntro => Pick(
            "This computer cannot run Linux with DSL yet. Setup found:",
            "이 컴퓨터는 아직 DSL로 Linux를 실행할 수 없습니다. 설치 프로그램이 찾은 것은 다음과 같습니다.",
            "このコンピューターでは、まだ DSL で Linux を実行できません。見つかった原因:",
            "这台计算机还不能用 DSL 运行 Linux。安装程序发现：",
            "這台電腦還不能用 DSL 執行 Linux。安裝程式發現：",
            "Este equipo todavía no puede ejecutar Linux con DSL. El programa de instalación encontró:",
            "Cet ordinateur ne peut pas encore exécuter Linux avec DSL. Le programme a trouvé :",
            "Dieser Computer kann Linux mit DSL noch nicht ausführen. Setup hat festgestellt:",
            "Este computador ainda não pode executar o Linux com o DSL. O programa encontrou:",
            "Этот компьютер пока не может запускать Linux с помощью DSL. Программа установки обнаружила:",
            "Questo computer non può ancora eseguire Linux con DSL. Il programma ha trovato:",
            "Máy tính này chưa thể chạy Linux bằng DSL. Trình cài đặt phát hiện:",
            "Komputer ini belum bisa menjalankan Linux dengan DSL. Penyiapan menemukan:",
            "Bu bilgisayar DSL ile henüz Linux çalıştıramaz. Kurulumun bulduğu:");

        /// <summary>After that list.</summary>
        public static string VirtualizationAsk => Pick(
            "Turn these on now? Setup changes only what is listed, then recommends restarting the computer. If you install without turning them on, Linux does not start until they are on; running setup again offers it again. If you cancel setup, nothing is installed or changed.",
            "지금 켜시겠습니까? 설치 프로그램은 적힌 것만 바꾸고, 그런 다음 컴퓨터를 다시 시작하도록 권합니다. 켜지 않고 설치하면 켤 때까지 Linux가 시작되지 않으며, 설치 프로그램을 다시 실행하면 다시 물어봅니다. 설치를 취소하면 아무것도 설치하거나 바꾸지 않습니다.",
            "今すぐ有効にしますか? 変更するのは一覧にあるものだけで、そのあとコンピューターの再起動をおすすめします。有効にせずにインストールすると、有効にするまで Linux は起動しません。セットアップをもう一度実行すると、また確認します。セットアップをキャンセルすると、何もインストールされず、変更もされません。",
            "现在打开吗？安装程序只更改列出的项目，然后建议重新启动计算机。如果不打开就安装，在打开之前 Linux 无法启动；再次运行安装程序会再次询问。如果取消安装，则不会安装或更改任何内容。",
            "現在開啟嗎？安裝程式只會變更列出的項目，然後建議重新啟動電腦。如果不開啟就安裝，在開啟之前 Linux 無法啟動；再次執行安裝程式會再次詢問。如果取消安裝，則不會安裝或變更任何內容。",
            "¿Activarlo ahora? El programa solo cambia lo indicado y después recomienda reiniciar el equipo. Si instala sin activarlo, Linux no se iniciará hasta que lo esté; al ejecutar de nuevo el programa, volverá a preguntarlo. Si cancela, no se instala ni se cambia nada.",
            "Les activer maintenant ? Le programme ne modifie que ce qui est indiqué, puis recommande de redémarrer l'ordinateur. Si vous installez sans les activer, Linux ne démarrera pas avant qu'ils le soient ; relancer le programme le propose à nouveau. Si vous annulez, rien n'est installé ni modifié.",
            "Jetzt einschalten? Setup ändert nur das Aufgeführte und empfiehlt danach einen Neustart des Computers. Ohne Einschalten startet Linux erst, wenn es eingeschaltet ist; ein erneuter Start von Setup fragt wieder danach. Wenn Sie Setup abbrechen, wird nichts installiert oder geändert.",
            "Ativar agora? O programa muda apenas o que está listado e depois recomenda reiniciar o computador. Se instalar sem ativar, o Linux não inicia até que esteja ativado; executar o programa de novo volta a oferecer. Se cancelar, nada é instalado nem alterado.",
            "Включить сейчас? Программа изменит только перечисленное, а затем порекомендует перезагрузить компьютер. Если установить без включения, Linux не запустится, пока это не включено; при повторном запуске программа спросит снова. Если отменить установку, ничего не будет установлено или изменено.",
            "Attivarli ora? Il programma cambia solo quanto elencato, poi consiglia di riavviare il computer. Se installi senza attivarli, Linux non si avvia finché non lo sono; eseguendo di nuovo il programma, te lo richiede. Se annulli, non viene installato né modificato nulla.",
            "Bật ngay bây giờ? Trình cài đặt chỉ thay đổi những gì được liệt kê, sau đó khuyên khởi động lại máy tính. Nếu cài mà không bật, Linux sẽ không khởi động cho đến khi được bật; chạy lại trình cài đặt sẽ hỏi lại. Nếu hủy, sẽ không có gì được cài hay thay đổi.",
            "Aktifkan sekarang? Penyiapan hanya mengubah yang tercantum, lalu menyarankan memulai ulang komputer. Jika memasang tanpa mengaktifkannya, Linux tidak akan berjalan sampai diaktifkan; menjalankan penyiapan lagi akan menawarkannya lagi. Jika dibatalkan, tidak ada yang dipasang atau diubah.",
            "Şimdi açılsın mı? Kurulum yalnızca listelenenleri değiştirir, ardından bilgisayarı yeniden başlatmanızı önerir. Açmadan yüklerseniz bunlar açılana kadar Linux başlamaz; kurulumu yeniden çalıştırınca tekrar sorulur. İptal ederseniz hiçbir şey yüklenmez veya değiştirilmez.");

        /// <summary>The command line.</summary>
        public static string HelpText => Pick(
            "/install | /repair | /uninstall\n    installs, repairs or removes DSL.\n/quiet, /passive\n    no screens, or only the progress.\n    Only the programs are installed then:\n    each user adds Ubuntu with dsl install.\n/norestart\n    never restarts the computer.\n/log <file>\n    writes the log there.\nDSL_ENABLE_VIRTUALIZATION=1\n    turns on Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    DSL을 설치, 복구, 제거합니다.\n/quiet, /passive\n    화면 없이, 또는 진행만 보이며 합니다.\n    이때는 프로그램만 설치하며, 사용자는\n    dsl install로 Ubuntu를 추가합니다.\n/norestart\n    컴퓨터를 다시 시작하지 않습니다.\n/log <파일>\n    로그를 쓸 곳을 정합니다.\nDSL_ENABLE_VIRTUALIZATION=1\n    Windows 하이퍼바이저 플랫폼을 켭니다.",
            "/install | /repair | /uninstall\n    DSL をインストール、修復、削除します。\n/quiet、/passive\n    画面なし、または進行状況だけを表示します。\n    プログラムだけがインストールされ、Ubuntu は\n    各ユーザーが dsl install で追加します。\n/norestart\n    コンピューターを再起動しません。\n/log <ファイル>\n    ログの出力先を設定します。\nDSL_ENABLE_VIRTUALIZATION=1\n    Windows ハイパーバイザー プラットフォームを\n    有効にします。",
            "/install | /repair | /uninstall\n    安装、修复或删除 DSL。\n/quiet、/passive\n    不显示界面，或只显示进度。\n    此时只安装程序，每个用户用\n    dsl install 添加 Ubuntu。\n/norestart\n    从不重新启动计算机。\n/log <文件>\n    将日志写入该文件。\nDSL_ENABLE_VIRTUALIZATION=1\n    打开 Windows 虚拟机监控程序平台。",
            "/install | /repair | /uninstall\n    安裝、修復或移除 DSL。\n/quiet、/passive\n    不顯示畫面，或只顯示進度。\n    此時只安裝程式，每位使用者以\n    dsl install 新增 Ubuntu。\n/norestart\n    一律不重新啟動電腦。\n/log <檔案>\n    將記錄寫入該檔案。\nDSL_ENABLE_VIRTUALIZATION=1\n    開啟 Windows Hypervisor 平台。",
            "/install | /repair | /uninstall\n    instala, repara o quita DSL.\n/quiet, /passive\n    sin pantallas, o solo el progreso.\n    Entonces solo se instalan los programas:\n    cada usuario añade Ubuntu con dsl install.\n/norestart\n    nunca reinicia el equipo.\n/log <archivo>\n    escribe ahí el registro.\nDSL_ENABLE_VIRTUALIZATION=1\n    activa Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    installe, répare ou supprime DSL.\n/quiet, /passive\n    sans écran, ou seulement la progression.\n    Seuls les programmes sont alors installés :\n    chacun ajoute Ubuntu avec dsl install.\n/norestart\n    ne redémarre jamais l'ordinateur.\n/log <fichier>\n    y écrit le journal.\nDSL_ENABLE_VIRTUALIZATION=1\n    active Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    installiert, repariert oder entfernt DSL.\n/quiet, /passive\n    ohne Fenster oder nur mit Fortschritt.\n    Dann werden nur die Programme installiert:\n    Ubuntu fügt jeder mit dsl install hinzu.\n/norestart\n    startet den Computer nie neu.\n/log <Datei>\n    schreibt das Protokoll dorthin.\nDSL_ENABLE_VIRTUALIZATION=1\n    schaltet Windows Hypervisor Platform ein.",
            "/install | /repair | /uninstall\n    instala, repara ou remove o DSL.\n/quiet, /passive\n    sem telas, ou só com o progresso.\n    Só os programas são instalados:\n    cada usuário adiciona o Ubuntu com dsl install.\n/norestart\n    nunca reinicia o computador.\n/log <arquivo>\n    grava o log nesse arquivo.\nDSL_ENABLE_VIRTUALIZATION=1\n    ativa o Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    устанавливает, восстанавливает или удаляет DSL.\n/quiet, /passive\n    без окон или только с ходом установки.\n    Устанавливаются только программы: каждый\n    добавляет Ubuntu командой dsl install.\n/norestart\n    никогда не перезагружает компьютер.\n/log <файл>\n    записывает туда журнал.\nDSL_ENABLE_VIRTUALIZATION=1\n    включает Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    installa, ripara o rimuove DSL.\n/quiet, /passive\n    senza schermate, o solo l'avanzamento.\n    Vengono installati solo i programmi:\n    ognuno aggiunge Ubuntu con dsl install.\n/norestart\n    non riavvia mai il computer.\n/log <file>\n    scrive lì il registro.\nDSL_ENABLE_VIRTUALIZATION=1\n    attiva Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    cài đặt, sửa chữa hoặc gỡ DSL.\n/quiet, /passive\n    không có màn hình, hoặc chỉ hiện tiến độ.\n    Khi đó chỉ cài các chương trình: mỗi người\n    dùng thêm Ubuntu bằng dsl install.\n/norestart\n    không bao giờ khởi động lại máy tính.\n/log <tệp>\n    ghi nhật ký vào đó.\nDSL_ENABLE_VIRTUALIZATION=1\n    bật Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    memasang, memperbaiki, atau menghapus DSL.\n/quiet, /passive\n    tanpa layar, atau hanya kemajuannya.\n    Hanya programnya yang dipasang: setiap\n    pengguna menambah Ubuntu dengan dsl install.\n/norestart\n    tidak pernah memulai ulang komputer.\n/log <file>\n    menulis log ke sana.\nDSL_ENABLE_VIRTUALIZATION=1\n    mengaktifkan Windows Hypervisor Platform.",
            "/install | /repair | /uninstall\n    DSL'i yükler, onarır veya kaldırır.\n/quiet, /passive\n    ekransız veya yalnızca ilerlemeyle.\n    O zaman yalnızca programlar yüklenir:\n    Ubuntu'yu herkes dsl install ile ekler.\n/norestart\n    bilgisayarı asla yeniden başlatmaz.\n/log <dosya>\n    günlüğü oraya yazar.\nDSL_ENABLE_VIRTUALIZATION=1\n    Windows Hypervisor Platform'u açar.");
    }
}
