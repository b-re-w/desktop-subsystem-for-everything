# PROJECT

DSX의 로드맵이다. 앞으로 할 일과 아직 정하지 않은 것만 적는다.

- 왜 이렇게 만드는지와 결정: [docs/INTENT.md](docs/INTENT.md)
- 무엇을 약속하는지(요구사항과 수용 기준): [docs/SPEC.md](docs/SPEC.md)
- 조사와 측정: [docs/RESEARCH.md](docs/RESEARCH.md)
- 코어와 서브시스템의 모양: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)

## 이 문서를 고치는 때

1. 릴리스할 때마다 고친다. 그 릴리스로 끝난 항목은 지우고 CHANGELOG에 남긴다.
2. 소유자가 답한 질문은 지우고, 답은 INTENT와 SPEC에 결정으로 적는다.
3. 새로 미루는 일이나 새로 생긴 질문은 생긴 그 변경에서 여기에 더한다. 다른 문서에는 이 문서의 항목을 가리키기만 한다.

## 구현 방향

새 구조는 아래 순서로 만든다. 각 단계는 "넘어가는 조건"을 보인 뒤에 다음 단계로 간다.

### 왜 재는 것부터 하는가

가장 큰 위험은 Windows `arch/`의 메모리 관리가 진짜 커널의 기대를 정확히, 빠르게 따르느냐다. 여기서 막히면 구조 전체가 막히므로 이것부터 시험한다(RESEARCH R20).

이 구조에서는 앱의 시스템 콜 하나가 격리 칸을 나갔다 오는 일(VM exit) 한 번이 된다. 2026-12-06에 이 비용이 성패를 가른다고 봤고, 아직 재지 않았다(RESEARCH R7, R28). 첫 시험은 **WHP exit 왕복 시간과, FLO를 쓸 때 Android의 초당 시스템 콜 수**를 재는 것이다.

### 단계

| 단계 | 할 일 | 넘어가는 조건 | 근거 |
|---|---|---|---|
| 0 | **기준선 재기.** 세 값은 Windows `arch/`를 만들기 전에 지금 DSA에서 먼저 잴 수 있다. 쉬는 Android가 건드리는 메모리, 초당 시스템 콜 수, CTS 기준 통과율이다. 여기에 WHP exit 왕복 시간을 더한다 | 네 값이 잰 환경(빌드, 기계)과 함께 RESEARCH에 있다. WHP exit 왕복과 초당 시스템 콜 수로 계산한 전환 비용이 RESEARCH에 있다 | INTENT D1, D4, RESEARCH R14, R26, R28 |
| 1 | **코어를 `dsx/`로.** DSA 안에서 게스트 중립 코드(합성기, 창 규칙, 전원, 메모리, 디스크, 업데이트)를 떼어 내 DSA의 `dsx/`로 옮긴다. 새로 따로 쓰지 않는다. Core sync가 그것을 DSX로 가져온다. `session.rs`가 Android 프로토콜에 묶여 있는 것이 걸림돌이다 | 두 저장소 `develop`의 `dsx/`가 같고(X-FR-19), 옮긴 뒤에도 DSA의 Windows 동작이 전과 같다는 시험이 있다 | INTENT D16, ARCHITECTURE §5 |
| 2 | **커널 `arch/`.** 커널 소스에서 `arch/` 하나만 새로 만들고 나머지(VFS, binder, SELinux, 네트워크, 스케줄러, 메모리 관리)는 진짜를 그대로 쓴다. 커널은 여러 CPU에서 동시에 돈다(SMP) | 커널이 VM 없이 호스트 프로세스 하나로 `/init`까지 가고, 변경이 `arch/` 아래에만 있다(X-FR-1, X-FR-15) | INTENT D1 |
| 3 | **격리 칸과 시스템 콜 전달.** 게스트 프로세스마다 호스트 프로세스 하나와 격리 칸 하나(Windows는 WHP, macOS는 Hypervisor.framework). `syscall` 명령이 그대로 걸려 커널 프로세스로 간다 | 앱 바이너리를 고치지 않고 시스템 콜이 커널 프로세스에서 처리되고, 칸 안의 코드가 붙여 준 메모리 밖을 못 읽는다(X-FR-2). 단계 0의 WHP exit 값을 이 구현에서 다시 잰다 | INTENT D2, D6 |
| 4 | **fork.** 진짜 커널이 COW를 결정하고, `arch/`는 공유 메모리 구역을 두 격리 칸에 읽기 전용으로 붙였다가 쓰기가 일어난 페이지만 나눈다 | 위험과 첫 시험 1: zygote의 fork에서 격리 칸에 메모리를 붙이고 떼는 비용과 COW 정확성(X-FR-3) | INTENT D2, RESEARCH R5 |
| 5 | **binder와 커널의 나머지 정확성.** | 위험과 첫 시험 2~4: binder의 메모리 매핑, 시그널·`futex`·`ptrace`, 커널 파일 시스템이 호스트 캐시를 쓸 때 `/data`의 쓰기와 일관성(X-FR-6) | INTENT D1, D4 |
| 6 | **서비스.** 켜고 끄는 관리는 게스트의 `init`이 계속 맡는다(DSL은 systemd가 앱을 여는 데 필요한 최소 대상만 올린다). 게스트의 프로세스 상태를 호스트의 우선순위와 메모리 우선순위로 잇는다 | 게스트 서비스가 각각 호스트 프로세스로 보이고(X-FR-2), 우선순위가 이어진다(X-FR-17) | INTENT D4, D11 |
| 7 | **HAL과 장치.** 게스트의 드라이버나 HAL 자리에 DSX 것을 두고, 커널 프로세스가 호스트 API를 다른 호스트 프로그램처럼 부른다(`dsx/hal/`). Linux 커널 호스트는 통과 | X-FR-7, X-FR-8의 수용 기준. Linux 호스트에서는 X-FR-4, X-FR-16 | INTENT D3, D5 |
| 8 | **창.** 게스트 창마다 호스트 창 하나(`dsx/window/`) | X-FR-9, X-FR-10의 수용 기준을 실제 하드웨어에서 손으로 확인한다(SPEC §6) | INTENT D7 |
| 9 | **메모리 확인.** 위험과 첫 시험 5: 앱이 없을 때와 FLO를 띄웠을 때의 실제 RAM | X-NFR-5를 잰 값으로 보인다. 단계 0의 기준선과 같은 방법으로 잰다 | INTENT D1, D4 |
| 10 | **게스트.** 단계 2~9의 커널 프로세스와 격리 칸 위에 DSL을 먼저 만들고 그다음 DSW를 만든다 | L-*, W-*의 수용 기준 | INTENT D11, D12, D13, D15 |
| 11 | **DSG.** DSX의 게스트 가운데 DSG가 가장 나중이다 | G-*의 수용 기준 | INTENT D14, D15 |

### DSL 작업 계획 (2026-12-26 기준)

코어의 상태는 DSA 저장소의 `PROJECT.md`가 적는다. 여기에는 DSL만의 작업을 적는다. 상태의 뜻은 이렇다. "코드가 들어갔다"는 `develop`에 병합했다는 뜻이고, 실제 PC에서 확인했으면 따로 적는다. 서로의 파일을 고치지 않는 작업은 함께 진행한다(2026-12-26 소유자 요청).

**끝났거나 확인만 남은 것**

| 작업 | 상태 | 남은 확인 |
|---|---|---|
| Ubuntu Server 부팅(L-FR-1, L-FR-2, L-FR-3) | Windows와 Linux의 x86_64에서 된다(PR 328, 351, 352). 소유자의 PC(Windows 11)에 2026-12-24에 설치해 켜 두었다. 사용자가 켠 서비스도 다시 켤 때 시작한다(PR 374) | arm64와 macOS의 부팅(L6, L14) |
| `apt`, 네트워크, 호스트의 `localhost`(L-FR-3, X-FR-7, L-FR-20) | 코드가 들어갔다(PR 346, 357, 380) | 새 빌드를 소유자의 PC에 넣고 `apt update`의 시간을 다시 잰다 |
| 설정 앱(X-FR-20) | 첫 판이 들어갔다(PR 380) | 실제 PC |
| 설치 프로그램(X-FR-11) | 들어갔다(PR 384). CI에서 Windows x64, Linux x86_64와 ARM64의 설치, 업데이트, 제거를 통과했다(실행 51799797974). macOS는 같은 실행에서 끝까지 돌지 않았다 | 실제 PC, macOS |
| 시작 메뉴, 소리, 폴더와 드라이브, `\\dsx`(L-FR-5, X-FR-21, X-FR-22) | 코드가 들어갔다(PR 344, 345) | 실제 PC |
| 앱 창, 입력, IME, 클립보드(L-FR-4, L-FR-5, X-FR-9) | Linux 호스트만 들어갔다(PR 347) | 실제 Linux 데스크톱 |
| CUDA(L-FR-8, L-NFR-2) | 코드가 들어갔다(PR 348) | NVIDIA GPU가 있는 PC |
| `dsl shell`(L-FR-6, L-FR-12) | 된다(PR 328, 356) | 터미널 등록(L3) |
| WSL과 함께(L-FR-7) | 설치와 제거가 WSL을 건드리는 코드가 없다 | 설치 전후의 `.wslconfig`와 `wsl --list` 비교 |

**지금 함께 진행하는 것**

| ID | 작업 | 요구사항 | 상태 |
|---|---|---|---|
| L1 | 배포판 고르기와 기본 배포판, 셸의 사용자, 배포판 하나씩 켜고 끄기와 `dsl status --json`, 배포판별 설정 파일 | L-FR-10, L-FR-11, L-FR-13, L-FR-19 | 시작했다(2026-12-26) |
| L2 | 먼저, 배포판이 쓰는 파일의 내용을 호스트 파일 하나하나로 둔다. 지금은 `3c86cf59d`가 모두 희소 파일 하나(`data.img`, 1 TiB)에 넣었다. 2026-12-15의 소유자 결정(DSA INTENT D11, 가상 디스크가 없다)과 다르고, 공유 코어의 `hosted_data`가 이미 그 일을 한다. 그다음 배포판 내보내기, 가져오기, 받아 둔 파일로 설치, 폴더 고르기와 옮기기, 크기의 상한 | X-FR-6, L-FR-14, L-FR-15 | 시작했다(2026-12-26) |
| L3 | `dsl update`, `dsl --version`, Windows Terminal의 프로필 | L-FR-17, L-FR-6 | 시작했다(2026-12-26) |
| L4 | 게스트의 셸에서 Windows 프로그램 실행 | L-FR-18 | 시작했다(2026-12-26) |
| L5 | Windows 호스트의 앱 창. 공유 메모리에 그리는 앱부터 | L-FR-4, L-FR-5, X-FR-9 | 시작했다(2026-12-26) |
| L6 | arm64의 부팅을 CI에서 확인한다(Linux, 될 수 있으면 Windows) | L-FR-2, L-FR-3, L-FR-9 | 시작했다(2026-12-26) |
| L7 | Docker를 WSL2보다 적은 손실로 돌리기 | 요구사항의 문장은 아래 Q40 | 진행 중(`feat/dsl-docker`). 컨테이너의 실행, 빌드, 인터넷은 되고, 밖으로 연 포트와 사용자가 만든 네트워크의 이름 찾기가 남았다. `docker run` 하나가 CI의 Linux에서 약 1.9초, Windows에서 약 4.7초다 |

**앞의 일을 기다리는 것**

| ID | 작업 | 요구사항 | 기다리는 것 |
|---|---|---|---|
| L8 | 다른 디스크 연결 | L-FR-16 | L2. 디스크를 게스트에 잇는 같은 코드를 고친다 |
| L9 | 앱마다 자기 이름의 프로그램 | X-FR-2 | DSA의 합본. core의 코드(`dsx/process/named.rs`)가 거기에 있다 |
| L10 | 사용자가 창이 있는 앱을 열 때 프로세스 예측기를 쓰기 | X-FR-23 | DSA의 합본, L5 |
| L11 | 쉴 때 도는 것과 메모리 | L-NFR-1, X-NFR-5 | 소유자의 PC에서 새 빌드로 잰 값(`feat/dsl-rest`) |
| L12 | `rseq` 시스템 콜. WSL2의 커널에는 있고 DSL의 커널은 없다고 답한다. `tcmalloc`처럼 이것으로 CPU별 캐시를 만드는 프로그램이 느린 길로 간다 | L-FR-1 | 앱의 격리 칸 안에서 도는 커널(X-FR-33). 게스트로 돌아가는 같은 길을 고친다 |
| L13 | Windows와 macOS에서 GPU로 그리는 앱 | L-FR-4, X-FR-8 | L5와, 렌더러를 `dsx/`로 옮기는 일. DSA에서 같은 코드를 고치는 작업이 끝난 뒤에 옮긴다. 배포판에 넣을 게스트 Vulkan 드라이버도 필요하다 |
| L14 | macOS의 부팅과 앱 창 | L-FR-2, L-FR-4 | 실제 Mac. CI의 Mac에서는 격리 칸을 만들 수 없다 |
| L15 | Microsoft Store 배포(MSIX) | INTENT D23 | L9와 소유자의 답(D23의 시점) |

### DSW 작업 계획 (2026-12-26 기준)

DSW에는 서로 기다리지 않는 두 갈래가 있다. Windows 호스트의 샌드박스는 게스트 커널이 필요 없고, 나머지는 모두 진짜 NT 커널이 켜진 뒤의 일이다.

| ID | 작업 | 요구사항 | 상태 또는 기다리는 것 |
|---|---|---|---|
| W1 | 샌드박스: AppContainer와 작업 개체, 앱마다의 파일과 레지스트리, 설치와 제거 | W-FR-11, W-FR-12 | 진행 중(`feat/dsw-sandbox`). CI의 Windows x64에서 32비트 앱까지 돌고 시험 9개 중 8개를 통과했다. ARM64에서는 앱이 아직 시작되지 않는다 |
| W2 | 샌드박스에서 `.msi` 설치 | W-FR-11 | 진행 중(W1과 같은 브랜치) |
| W3 | 커널 도구: 지원하는 빌드 가리기, 고칠 곳의 목록 | W-FR-2, W-FR-3 | 진행 중(`feat/dsw-kernel`) |
| W4 | 앱과 커널 사이를 오가는 값의 시험. 우리가 쓴 작은 코드만 쓰고 Microsoft의 파일은 쓰지 않는다 | W-FR-1 | 시작했다(2026-12-26). 이 값이 Q41의 근거가 된다 |
| W5 | 진짜 커널의 첫 부팅: 함수 하나, 그다음 System 프로세스, 그다음 `smss.exe` | W-FR-1, W-FR-9 | Q41, Q42의 답 |
| W6 | Windows 받기 | W-FR-4 | W5. 커널이 되는 것을 본 뒤에 만든다 |
| W7 | 시스템 디스크, 사용자 파일, 네트워크, 입력 드라이버 | W-FR-6, W-FR-8 | W5 |
| W8 | 창마다의 화면과 바탕화면, 창의 정보를 보내는 에이전트 | W-FR-5, W-FR-10 | W5, W7 |
| W9 | GPU 드라이버 | W-FR-7 | W5와, 렌더러를 `dsx/`로 옮기는 일(L13) |
| W10 | 소리, 카메라, USB, 프린터, 배터리 드라이버 | W-FR-8 | W7 |

### DSG 작업 계획 (2026-12-26 기준)

DSG도 커널과 사용자 영역을 따로 시작할 수 있다. 사용자 영역의 라이브러리와 Metal은 커널 없이도 짓고 시험할 수 있는 부분이 있기 때문이다.

| ID | 작업 | 요구사항 | 상태 또는 기다리는 것 |
|---|---|---|---|
| G1 | XNU를 호스트 프로그램으로 켜기 | G-FR-1, G-FR-6 | 진행 중(`feat/dsg-xnu`). Windows와 Linux의 x86_64에서 버전 줄까지 나온다(실행 51814121567). 지금은 페이지 표(pmap)를 만들고, 그다음이 메모리, 스케줄러와 여러 CPU, 첫 프로세스다 |
| G2 | 사용자 영역의 바탕: 공개된 `dyld`, `Libsystem`, `objc4`, `libdispatch`를 Apple의 SDK 없이 짓는다 | G-FR-2, G-FR-6 | 시작했다(2026-12-26) |
| G3 | Metal: 앱의 `metallib`를 번역해 Vulkan으로 그린다 | G-FR-3 | 시작했다(2026-12-26). CI에서 소프트웨어 Vulkan으로 시험한다 |
| G4 | 첫 프로그램을 XNU 위에서 돌리기, launchd | G-FR-1, G-FR-2 | G1의 첫 프로세스, G2 |
| G5 | CoreFoundation, Foundation, Swift 런타임 | G-FR-2 | G2 |
| G6 | CoreGraphics, CoreText, Core Animation | G-FR-2 | G2, G3 |
| G7 | AppKit과 macOS 앱의 창 | G-FR-2 | G5, G6 |
| G8 | UIKit, SwiftUI, iOS 앱 | G-FR-4 | G7 |
| G9 | x86 호스트에서 ARM 코드 번역 | G-FR-4 | G4 |
| G10 | 소리와 영상 | G-FR-2 | G5 |
| G11 | macOS 호스트에서 Apple의 프레임워크 쓰기 | G-FR-2 | G4와 실제 Mac |

### 먼저 잴 것과 남은 측정

| 항목 | 내용 | 근거 |
|---|---|---|
| 시스템 콜 비용 | WHP exit 왕복 시간과, 앱을 쓸 때의 초당 시스템 콜 수 | RESEARCH R7, R28 |
| 쉬는 게스트가 건드리는 메모리 | 쉬는 Android가 실제로 건드리는 메모리 양. 가장 불확실한 값이다 | RESEARCH R10, R26 |
| 호환성 | Android 호환성 시험(CTS)을 지금 DSA와 새 구조에서 둘 다 돌려 통과율을 비교한다 | INTENT D1 |
| 커널 프로세스의 실제 크기 | 지금 VM 커널은 회수 불가 slab 77, 페이지 표 28, vmalloc 41 MiB. 호스트가 건드리지 않은 페이지를 내보내는 속도, 앱이 떠 있을 때의 값 | RESEARCH R10, R26 |
| 통과 목록 | Linux 커널 호스트에서 통과시킬 호출의 목록은 측정으로 정한다 | INTENT D3 |
| 커널 주소 상수 | `ntoskrnl.exe`의 높은 주소 상수 4,768곳을 종류별로 나누기 | RESEARCH R6 |

### 시스템 콜 비용을 줄일 후보

줄일 방법의 후보(모두 미확인): 커널 없이 처리할 수 있는 가벼운 호출(`clock_gettime` 같은 vDSO)은 격리 칸 안에서 끝내고, binder처럼 자주 도는 경로는 한 번의 exit에 여러 일을 묶는다.

## 조사 과제

### 서브시스템별 iOS 호스트 가능성

DSA는 iOS 호스트를 정했다. WKWebView의 WebContent 프로세스는 JIT을 쓸 수 있고 앱 프로세스는 쓸 수 없으므로, 네이티브 iOS 앱 안에서 WebAssembly 호스트를 만든다. wasm은 게스트 프로세스마다의 격리 칸으로만 쓰고, 커널은 같은 WebContent 안에서 wasm으로 빌드해 복사 없이 돌린다. 그래픽은 네이티브(gfxstream과 MoltenVK)다. 사이드로딩 빌드와 원격 형태는 없다. 근거와 조사는 DSA 저장소 `develop`의 문서에 있다(DSA 문서는 `develop`에만 있다): [R146](https://github.com/thisisthepy/desktop-subsystem-for-android/blob/develop/docs/RESEARCH.md), [R147](https://github.com/thisisthepy/desktop-subsystem-for-android/blob/develop/docs/RESEARCH.md), [D40](https://github.com/thisisthepy/desktop-subsystem-for-android/blob/develop/docs/INTENT.md).

DSX의 각 서브시스템이 같은 구조로 iOS에서 돌 수 있는지 알아낸다. 결과는 RESEARCH에 적고, 서브시스템마다 가능, 조건부, 불가능 가운데 하나로 정한다.

| 대상 | 알아낼 것 |
|---|---|
| DSL | 진짜 Linux 커널을 소스에서 wasm으로 빌드할 수 있는가. 새 `arch/`를 DSA와 같은 것으로 쓸 수 있는가. 배포판 사용자 공간(systemd 최소 대상 포함)이 wasm 격리 칸에서 그대로 도는가 |
| DSG | 진짜 XNU를 소스에서 wasm으로 빌드할 수 있는가. XNU가 가정하는 CPU 기능, Mach 메모리 관리, 커널 확장 경계가 wasm에서 성립하는가. DSX가 직접 만드는 프레임워크를 wasm 격리 칸이나 네이티브 쪽 어디에 둘 수 있는가 |
| DSW | `ntoskrnl.exe`는 소스 없이 바이너리를 바이너리 수준에서 패치해 쓴다. 이 커널과 모든 Windows 바이너리를 wasm으로 바이너리 번역해야 하므로 불가능할 수 있다. 번역이 가능한지, 가능하다면 성능과 정확성이 어떤지, 불가능하다면 어떤 부분에서 막히는지 |
| 모두의 한계 | 게스트가 실행 중에 만드는 코드(JIT, 동적 코드 생성)를 wasm에서 어떻게 받는가. wasm32의 4 GiB 메모리 한도와 WebContent의 jetsam(메모리 초과 종료) 아래에서 서브시스템별로 몇 개의 프로세스가 들어가는가. 앱이 화면 밖으로 나가면 멈추는 문제를 서브시스템별로 어떻게 다루는가 |

## 열린 질문

| ID | 질문 |
|---|---|
| Q3 | 코드 서명: 인증서는 SignPath Foundation(오픈 소스에 무료)으로 정했고 아직 신청하지 않았다. 우리 프로그램에 링크한 라이브러리와, 우리 프로그램이 올리는 커널 파일은 따로 서명할 Windows 파일이 아니다(DSA 저장소의 RESEARCH R74) |
| Q40 | DSL의 Docker에 요구사항을 둘 것인가. 제안: L-FR-21 "배포판에서 Docker를 WSL에서처럼 쓴다"(배포판의 패키지로 설치하고 전용 엔진이나 명령을 만들지 않는다), L-NFR-3 "Docker가 WSL2보다 느리지 않다"(같은 PC에서 같은 스크립트로 잰다). 목표는 2026-12-25에 소유자가 정했고 문장은 아직 정하지 않았다 |
| Q41 | DSW의 커널을 어디서 돌리는가. D12는 NT 커널을 커널 프로세스의 보통 코드로 돌리며 특권 명령 수천 곳을 고친다고 정했다. 2026-12-26의 조사는 커널을 System 프로세스의 격리 칸 안에서 돌리면 그 명령을 고치지 않아도 된다고 봤다. 대신 커널이 격리 칸에서만 돌고, 앱의 콜마다 칸 둘을 오간다(약 10 µs로 추정). 콜을 앱의 칸 안에서 끝내는 X-FR-33은 소스가 없는 NT에서는 아직 풀리지 않았다. 격리 칸을 쓰지 않는 Linux 호스트에서는 이 방법을 쓸 수 없다. W4의 측정값과 함께 정한다 |
| Q42 | 사용자의 `ntoskrnl.exe`를 실제로 돌리는 시험을 시작해도 되는가. Windows 사용권은 역공학과 수정을 금한다(D12). 조사한 방법은 파일의 코드를 고치지 않지만, 공개 심볼로 구조를 읽고 만든 회사가 생각하지 않은 환경에서 돌린다 |
| Q43 | 작업 관리자의 "(Sandbox)" 표시. X-FR-12는 작업 관리자에서도 샌드박스임이 보여야 한다고 정했다. 작업 관리자의 이름은 앱의 서명된 파일 안에서 오므로, 그것을 바꾸면 앱의 파일을 고치지 않는다는 X-NFR-4를 어긴다. 창 제목, 시작 메뉴, 작업 표시줄, 설치된 앱 목록에는 표시한다 |
| Q44 | DSG가 고정할 판. G-FR-7은 macOS 27인데 Apple이 그 XNU 소스를 아직 공개하지 않았다(2026-12-26). 제안: 공개될 때까지 가장 새 공개 판(macOS 26 계열, `xnu-12377.121.6`)으로 만들고 공개되면 옮긴다 |

## 다시 확인할 것

설계 논의에서 기억에 기대어 적은 내용이다. 구현 전에 문서로 확인한다.

- Win32 API에는 fork가 없지만 NT 커널에는 있다. WSL1의 `lxcore.sys`는 NT 메모리 관리자에게 주소 공간을 copy-on-write로 복제하게 해서 fork를 처리했다. 사용자 모드에서도 `RtlCloneUserProcess`, `NtCreateProcessEx`로 부를 수 있다(RESEARCH R5).
- Windows Terminal 프래그먼트의 경로: 설치 프로그램이 모든 사용자용은 `%ProgramData%\Microsoft\Windows Terminal\Fragments\DSA`, 사용자별은 `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\DSA`에 JSON 파일을 둔다(SPEC L-FR-6).
