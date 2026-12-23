//! Bảng chữ cho [`super::doc_viet_tat`], sinh từ `modules/doc-viettat/du_lieu.py` (CC0) rồi sửa: viết tắt thường gặp có nhiều nghĩa
//! chuyển sang bảng mơ hồ; thêm đơn vị diện tích, thể tích và ký hiệu tiền.

/// Tên chữ cái để đánh vần.
pub(super) const TEN_CHU: &[(char, &str)] = &[
    ('A', "a"), ('B', "bê"), ('C', "xê"), ('D', "đê"), ('Đ', "đê"), ('E', "e"), ('F', "ép"), ('G', "gờ"),
    ('H', "hát"), ('I', "i"), ('J', "giây"), ('K', "ca"), ('L', "lờ"), ('M', "mờ"), ('N', "nờ"), ('O', "ô"),
    ('P', "phê"), ('Q', "qui"), ('R', "rờ"), ('S', "ét"), ('T', "tê"), ('U', "u"), ('V', "vê"), ('W', "vê kép"),
    ('X', "ích"), ('Y', "i"), ('Z', "dét"),
];

/// Đơn vị đứng ngay sau số.
pub(super) const DON_VI: &[(&str, &str)] = &[
    ("km/h", "ki lô mét trên giờ"), ("m/s", "mét trên giây"), ("kWh", "ki lô oát giờ"), ("kwh", "ki lô oát giờ"),
    ("Wh", "oát giờ"), ("kcal", "ki lô ca lo"), ("cal", "ca lo"), ("mAh", "mi li am pe giờ"), ("Ah", "am pe giờ"),
    ("Gbps", "gi ga bít trên giây"), ("Mbps", "mê ga bít trên giây"), ("kbps", "ki lô bít trên giây"),
    ("GHz", "gi ga héc"), ("MHz", "mê ga héc"), ("kHz", "ki lô héc"), ("Hz", "héc"), ("kW", "ki lô oát"),
    ("MW", "mê ga oát"), ("W", "oát"), ("V", "vôn"), ("mV", "mi li vôn"), ("mA", "mi li am pe"), ("A", "am pe"),
    ("Nm", "niu tơn mét"), ("N", "niu tơn"), ("km", "ki lô mét"), ("cm", "xen ti mét"), ("mm", "mi li mét"),
    ("nm", "na nô mét"), ("m", "mét"), ("kg", "ki lô gam"), ("mg", "mi li gam"), ("g", "gam"), ("ml", "mi li lít"),
    ("lít", "lít"), ("lit", "lít"), ("l", "lít"), ("ph", "phút"), ("h", "giờ"), ("s", "giây"), ("°C", "độ C"),
    ("%", "phần trăm"), ("K", "ken vin"), ("mmol/L", "mi li mol trên lít"), ("mol/L", "mol trên lít"),
    ("mmol", "mi li mol"), ("mol", "mol"), ("TB", "tê ra bai"), ("GB", "gi ga bai"), ("MB", "mê ga bai"),
    ("KB", "ki lô bai"), ("ha", "héc ta"), ("m2", "mét vuông"), ("m²", "mét vuông"), ("km2", "ki lô mét vuông"),
    ("km²", "ki lô mét vuông"), ("cm2", "xen ti mét vuông"), ("cm²", "xen ti mét vuông"), ("m3", "mét khối"),
    ("m³", "mét khối"), ("cm3", "xen ti mét khối"), ("cm³", "xen ti mét khối"), ("μg", "mi crô gam"),
    ("µg", "mi crô gam"), ("mcg", "mi crô gam"), ("dB", "đề xi ben"), ("°F", "độ ép"), ("k", "nghìn"),
    ("tr", "triệu"),
];

/// Mã và ký hiệu tiền.
pub(super) const TIEN_TE: &[(&str, &str)] = &[
    ("VND", "đồng"), ("VNĐ", "đồng"), ("đ", "đồng"), ("USD", "đô la Mỹ"), ("EUR", "ơ rô"), ("JPY", "yên Nhật"),
    ("CNY", "nhân dân tệ"), ("GBP", "bảng Anh"), ("KRW", "uôn Hàn Quốc"), ("SGD", "đô la Xin ga po"),
    ("THB", "bạt Thái"), ("AUD", "đô la Úc"), ("CAD", "đô la Ca na đa"), ("HKD", "đô la Hồng Kông"),
    ("TWD", "đài tệ"), ("CHF", "phrăng Thụy Sĩ"), ("INR", "ru pi Ấn Độ"), ("RUB", "rúp Nga"),
    ("MYR", "rinh gít Ma lai xi a"), ("IDR", "ru pi a In đô nê xi a"), ("BTC", "bít côi"), ("ETH", "ê thơ ri um"),
    ("USDT", "u ét đê tê"), ("₫", "đồng"), ("$", "đô la Mỹ"), ("€", "ơ rô"), ("£", "bảng Anh"), ("¥", "yên Nhật"),
];

/// 118 nguyên tố.
pub(super) const NGUYEN_TO: &[(&str, &str)] = &[
    ("H", "hi đrô"), ("He", "hê li"), ("Li", "li ti"), ("Be", "bê ri"), ("B", "bo"), ("C", "các bon"), ("N", "ni tơ"),
    ("O", "ô xi"), ("F", "phờ lo"), ("Ne", "nê ông"), ("Na", "nát tri"), ("Mg", "ma giê"), ("Al", "nhôm"),
    ("Si", "si líc"), ("P", "phốt pho"), ("S", "lưu huỳnh"), ("Cl", "cờ lo"), ("Ar", "a gông"), ("K", "ka li"),
    ("Ca", "can xi"), ("Sc", "xcan đi"), ("Ti", "ti tan"), ("V", "va na đi"), ("Cr", "crôm"), ("Mn", "man gan"),
    ("Fe", "sắt"), ("Co", "cô ban"), ("Ni", "ni ken"), ("Cu", "đồng"), ("Zn", "kẽm"), ("Ga", "ga li"),
    ("Ge", "giéc ma ni"), ("As", "a xen"), ("Se", "xê len"), ("Br", "brôm"), ("Kr", "kríp tôn"), ("Rb", "ru bi đi"),
    ("Sr", "xtrôn ti"), ("Y", "y tri"), ("Zr", "di cô ni"), ("Nb", "ni ô bi"), ("Mo", "mô líp đen"),
    ("Tc", "tếch nê ti"), ("Ru", "ru tê ni"), ("Rh", "rô đi"), ("Pd", "pa la đi"), ("Ag", "bạc"), ("Cd", "ca đi mi"),
    ("In", "in đi"), ("Sn", "thiếc"), ("Sb", "an ti moan"), ("Te", "tê lu"), ("I", "i ốt"), ("Xe", "xê nông"),
    ("Cs", "xê si"), ("Ba", "ba ri"), ("La", "lan tan"), ("Ce", "xê ri"), ("Pr", "pra xê ô đim"), ("Nd", "nê ô đim"),
    ("Pm", "prô mê ti"), ("Sm", "sa ma ri"), ("Eu", "ơ rô pi"), ("Gd", "ga đô li ni"), ("Tb", "téc bi"),
    ("Dy", "đi xprô xi"), ("Ho", "hôn mi"), ("Er", "éc bi"), ("Tm", "tu li"), ("Yb", "y téc bi"), ("Lu", "lu tê xi"),
    ("Hf", "háp ni"), ("Ta", "tan tan"), ("W", "vôn fram"), ("Re", "rê ni"), ("Os", "ô xmi"), ("Ir", "i ri đi"),
    ("Pt", "pla tin"), ("Au", "vàng"), ("Hg", "thủy ngân"), ("Tl", "ta li"), ("Pb", "chì"), ("Bi", "bít mút"),
    ("Po", "pô lô ni"), ("At", "a xta tin"), ("Rn", "ra đông"), ("Fr", "phran xi"), ("Ra", "ra đi"),
    ("Ac", "ác ti ni"), ("Th", "thô ri"), ("Pa", "prô tác ti ni"), ("U", "u ra ni"), ("Np", "nép tu ni"),
    ("Pu", "plu tô ni"), ("Am", "a mê ri xi"), ("Cm", "cu ri"), ("Bk", "béc kê li"), ("Cf", "ca li phoóc ni"),
    ("Es", "anh xtai ni"), ("Fm", "phéc mi"), ("Md", "men đê lê vi"), ("No", "nô bê li"), ("Lr", "lô ren xi"),
    ("Rf", "rơ dơ phoóc đi"), ("Db", "đúp ni"), ("Sg", "xi bo gi"), ("Bh", "bô ri"), ("Hs", "ha xi"),
    ("Mt", "mai nơ ri"), ("Ds", "đam xta đi"), ("Rg", "rơn ghen"), ("Cn", "cô péc ni xi"), ("Nh", "ni hô ni"),
    ("Fl", "phlê rô vi"), ("Mc", "mát cô vi"), ("Lv", "li vơ mo ri"), ("Ts", "ten nê xin"), ("Og", "ô ga nét xôn"),
];

/// Tiếng xưng hô: chữ đứng cạnh là tên người, không phải nguyên tố.
pub(super) const XUNG_HO: &str = "\
    anh bà bác bé bạn bệnh bố cha cháu chú chị chồng con cô cậu cụ dì dượng em giáo giả luật má mẹ mợ nhân sĩ sư \
    thím thầy tiến tác u viên vợ ông";

/// Viết tắt một nghĩa.
pub(super) const MOT_NGHIA: &[(&str, &str)] = &[
    ("UBND", "Ủy ban nhân dân"), ("HĐND", "Hội đồng nhân dân"), ("CSGT", "cảnh sát giao thông"),
    ("PCCC", "phòng cháy chữa cháy"), ("BHYT", "bảo hiểm y tế"), ("BHXH", "bảo hiểm xã hội"),
    ("CMND", "chứng minh nhân dân"), ("CCCD", "căn cước công dân"), ("THPT", "trung học phổ thông"),
    ("THCS", "trung học cơ sở"), ("ĐH", "đại học"), ("CĐ", "cao đẳng"), ("PGS", "phó giáo sư"), ("TS", "tiến sĩ"),
    ("ThS", "thạc sĩ"), ("BS", "bác sĩ"), ("GĐ", "giám đốc"), ("PGD", "phó giám đốc"), ("BQL", "ban quản lý"),
    ("DNNN", "doanh nghiệp nhà nước"), ("NĐ-CP", "nghị định Chính phủ"), ("QĐ-UBND", "quyết định Ủy ban nhân dân"),
    ("TT-BTC", "thông tư Bộ Tài chính"), ("TW", "trung ương"), ("BCH", "ban chấp hành"), ("KTX", "ký túc xá"),
    ("NXB", "nhà xuất bản"), ("VĐV", "vận động viên"), ("HLV", "huấn luyện viên"), ("HCV", "huy chương vàng"),
    ("HCB", "huy chương bạc"), ("HCĐ", "huy chương đồng"), ("CLB", "câu lạc bộ"), ("ĐTQG", "đội tuyển quốc gia"),
    ("ODA", "vốn hỗ trợ phát triển chính thức"), ("FDI", "đầu tư trực tiếp nước ngoài"),
    ("GDP", "tổng sản phẩm quốc nội"), ("CPI", "chỉ số giá tiêu dùng"), ("WTO", "tổ chức thương mại thế giới"),
    ("WHO", "tổ chức y tế thế giới"), ("WB", "ngân hàng thế giới"), ("IMF", "quỹ tiền tệ quốc tế"),
    ("ASEAN", "hiệp hội các quốc gia Đông Nam Á"), ("APEC", "diễn đàn hợp tác kinh tế châu Á Thái Bình Dương"),
    ("UNESCO", "tổ chức giáo dục khoa học và văn hoá liên hợp quốc"), ("UNICEF", "quỹ nhi đồng liên hợp quốc"),
    ("BTV", "biên tập viên"), ("MC", "người dẫn chương trình"), ("NSND", "nghệ sĩ nhân dân"),
    ("NSƯT", "nghệ sĩ ưu tú"), ("SV", "sinh viên"), ("HS", "học sinh"), ("NV", "nhân viên"),
    ("KCN", "khu công nghiệp"), ("KCX", "khu chế xuất"), ("BOT", "xây dựng kinh doanh chuyển giao"),
    ("BT", "xây dựng chuyển giao"), ("PPP", "hợp tác công tư"), ("ATM", "máy rút tiền tự động"),
    ("POS", "máy quẹt thẻ"), ("STK", "số tài khoản"), ("VCB", "ngân hàng Ngoại thương"),
    ("BIDV", "ngân hàng Đầu tư và Phát triển"), ("TCB", "ngân hàng Kỹ thương"),
    ("VPB", "ngân hàng Việt Nam Thịnh vượng"), ("ACB", "ngân hàng Á Châu"), ("SHB", "ngân hàng Sài Gòn Hà Nội"),
    ("HDB", "ngân hàng Phát triển Thành phố Hồ Chí Minh"), ("STB", "ngân hàng Sài Gòn Thương tín"),
    ("TPB", "ngân hàng Tiên Phong"), ("MSB", "ngân hàng Hàng hải"), ("OCB", "ngân hàng Phương Đông"),
    ("VIB", "ngân hàng Quốc tế"), ("SCB", "ngân hàng Sài Gòn"), ("TP.HCM", "Thành phố Hồ Chí Minh"), ("HN", "Hà Nội"),
    ("ĐN", "Đà Nẵng"), ("SG", "Sài Gòn"), ("QL", "quốc lộ"), ("TL", "tỉnh lộ"), ("BX", "bến xe"), ("BV", "bệnh viện"),
    ("PK", "phòng khám"), ("KTS", "kiến trúc sư"), ("KS", "kỹ sư"), ("ThS.BS", "thạc sĩ bác sĩ"),
    ("PGS.TS", "phó giáo sư tiến sĩ"), ("GS.TS", "giáo sư tiến sĩ"), ("GS", "giáo sư"),
    ("TNHH", "trách nhiệm hữu hạn"), ("Cty", "công ty"), ("Tp", "thành phố"), ("Tx", "thị xã"), ("Tt", "thị trấn"),
    ("HĐQT", "hội đồng quản trị"), ("TGĐ", "tổng giám đốc"), ("PTGĐ", "phó tổng giám đốc"),
    ("TPKD", "trưởng phòng kinh doanh"), ("KTT", "kế toán trưởng"), ("KCS", "kiểm tra chất lượng sản phẩm"),
    ("CSDL", "cơ sở dữ liệu"), ("CNTT", "công nghệ thông tin"), ("ATGT", "an toàn giao thông"),
    ("ATVSTP", "an toàn vệ sinh thực phẩm"), ("TN&MT", "Tài nguyên và Môi trường"), ("GD&ĐT", "Giáo dục và Đào tạo"),
    ("KH&CN", "Khoa học và Công nghệ"), ("VH-TT-DL", "Văn hoá Thể thao và Du lịch"),
    ("LĐ-TB-XH", "Lao động Thương binh và Xã hội"), ("TTg", "Thủ tướng"), ("TTr", "Thanh tra"),
    ("TAND", "Tòa án nhân dân"), ("VKSND", "Viện kiểm sát nhân dân"), ("TH&CL", "Thương hiệu và Công luận"),
    ("TTXVN", "Thông tấn xã Việt Nam"), ("VOV", "Đài Tiếng nói Việt Nam"), ("VTV", "Đài Truyền hình Việt Nam"),
    ("HTV", "Đài Truyền hình Thành phố Hồ Chí Minh"), ("CSKH", "chăm sóc khách hàng"), ("GCN", "giấy chứng nhận"),
    ("GPLX", "giấy phép lái xe"), ("ĐKXD", "đăng ký xây dựng"), ("QLTT", "quản lý thị trường"),
    ("QLDA", "quản lý dự án"), ("đ/c", "đồng chí"), ("K/g", "kính gửi"), ("v/v", "về việc"), ("tr.", "trang"),
    ("Nxb", "Nhà xuất bản"), ("KĐT", "khu đô thị"), ("KDC", "khu dân cư"), ("SXKD", "sản xuất kinh doanh"),
    ("HĐLĐ", "hợp đồng lao động"), ("TCT", "tổng công ty"), ("TĐ", "tập đoàn"), ("NĐ", "nghị định"),
    ("QĐ", "quyết định"), ("NQ", "nghị quyết"), ("TTLT", "thông tư liên tịch"), ("TP", "thành phố"),
    ("TP.", "thành phố"), ("Tp.", "thành phố"), ("Tx.", "thị xã"), ("TPHCM", "Thành phố Hồ Chí Minh"),
    ("TP HCM", "Thành phố Hồ Chí Minh"), ("TP. HCM", "Thành phố Hồ Chí Minh"), ("HCM", "Hồ Chí Minh"),
];

/// Ký hiệu loại văn bản hành chính (Nghị định 30/2020/NĐ-CP) và cơ quan ban hành; chỉ dùng trong số hiệu văn bản.
pub(super) const VAN_BAN: &[(&str, &str)] = &[
    ("NQ", "nghị quyết"), ("QĐ", "quyết định"), ("CT", "chỉ thị"), ("QC", "quy chế"), ("TC", "thông cáo"),
    ("TB", "thông báo"), ("HD", "hướng dẫn"), ("KH", "kế hoạch"), ("PA", "phương án"), ("ĐA", "đề án"),
    ("DA", "dự án"), ("BC", "báo cáo"), ("BB", "biên bản"), ("HĐ", "hợp đồng"), ("CĐ", "công điện"),
    ("NĐ", "nghị định"), ("TT", "thông tư"), ("CP", "Chính phủ"), ("QH", "Quốc hội"), ("BTC", "Bộ Tài chính"),
];

/// Viết tắt nhiều nghĩa: đánh vần và báo lại cho người gọi.
pub(super) const MO_HO: &[(&str, &[&str])] = &[
    ("BTC", &["ban tổ chức", "bít côi"]),
    ("UV", &["ủy viên", "tia cực tím"]),
    ("CP", &["Chính phủ", "cổ phần", "cổ phiếu"]),
    ("ĐT", &["điện thoại", "đội tuyển", "đầu tư", "đào tạo"]),
    ("DV", &["dịch vụ", "đoàn viên"]),
    ("VĐ", &["vấn đề", "vận động"]),
    ("NS", &["ngân sách", "nghệ sĩ", "năng suất"]),
    ("KH", &["kế hoạch", "khách hàng", "khoa học"]),
    ("PT", &["phát triển", "phương tiện"]),
    ("HD", &["hướng dẫn", "hợp đồng"]),
    ("TG", &["thời gian", "thế giới", "tổng giám đốc"]),
    ("CD", &["công dân", "chiến dịch", "đĩa CD"]),
    ("PC", &["phiếu chuyển", "máy tính cá nhân"]),
    ("TC", &["tài chính", "tiêu chuẩn", "tổ chức"]),
    ("CN", &["Chủ nhật", "chi nhánh", "công nghiệp", "công nhân"]),
    ("CT", &["chỉ thị", "công ty", "chương trình", "Cần Thơ"]),
    ("HP", &["Hải Phòng", "học phần"]),
    ("MB", &["ngân hàng Quân đội", "miền Bắc"]),
    ("TT", &["trung tâm", "thông tư", "thị trấn", "thứ tự"]),
];
