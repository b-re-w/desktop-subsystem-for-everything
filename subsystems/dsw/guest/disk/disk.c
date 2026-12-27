/* The guest's system disk: a storage driver whose disk is what the kernel's process says it is.
 *
 * There is no hardware and nothing that looks like some. Windows' own port driver (Storport) takes the requests, and
 * this one hands each to the process that runs the kernel, by one instruction. When that comes back the request is done,
 * so nothing waits for an interrupt and nobody asks again.
 */

#include <ntddk.h>
#include <storport.h>
#include <srbhelper.h>

/* What the process is asked for. The numbers are those of kernel/nt/src/disk.rs. */
#define ASK_ABOUT 0
#define ASK_READ 1

/* What it is asked with, and 0 for what it did. */
ULONG DswAsk(ULONG64 What, ULONG64 At, ULONG64 Length, PVOID Memory);

#define BLOCK 512
/* As much as the memory manager reads in one go, and more than it writes. */
#define LONGEST (1024 * 1024)

typedef struct _ABOUT {
    /* How many bytes the disk has, and what tells it from others: the same as its list of partitions says. */
    ULONG64 Length;
    UCHAR Id[16];
} ABOUT, *PABOUT;

DRIVER_INITIALIZE DriverEntry;
HW_INITIALIZE DiskInitialize;
HW_STARTIO DiskStartIo;
HW_RESET_BUS DiskResetBus;
HW_ADAPTER_CONTROL DiskControl;
HW_FREE_ADAPTER_RESOURCES DiskFree;
VIRTUAL_HW_FIND_ADAPTER DiskFind;

ULONG
DiskFind(
    _In_ PVOID Extension,
    _In_ PVOID Context,
    _In_ PVOID Bus,
    _In_ PVOID Lower,
    _In_ PCHAR Arguments,
    _Inout_ PPORT_CONFIGURATION_INFORMATION Configuration,
    _Out_ PBOOLEAN Again)
{
    PABOUT about = Extension;

    UNREFERENCED_PARAMETER(Context);
    UNREFERENCED_PARAMETER(Bus);
    UNREFERENCED_PARAMETER(Lower);
    UNREFERENCED_PARAMETER(Arguments);

    *Again = FALSE;
    if (DswAsk(ASK_ABOUT, 0, sizeof(*about), about) != 0 || about->Length < BLOCK) {
        return SP_RETURN_NOT_FOUND;
    }
    Configuration->VirtualDevice = TRUE;
    Configuration->MaximumTransferLength = LONGEST;
    Configuration->NumberOfPhysicalBreaks = SP_UNINITIALIZED_VALUE;
    Configuration->AlignmentMask = 0;
    Configuration->NumberOfBuses = 1;
    Configuration->MaximumNumberOfTargets = 1;
    Configuration->MaximumNumberOfLogicalUnits = 1;
    Configuration->InitiatorBusId[0] = 1;
    Configuration->ScatterGather = TRUE;
    Configuration->Master = TRUE;
    Configuration->CachesData = FALSE;
    Configuration->WmiDataProvider = FALSE;
    Configuration->SynchronizationModel = StorSynchronizeFullDuplex;
    return SP_RETURN_FOUND;
}

BOOLEAN
DiskInitialize(_In_ PVOID Extension)
{
    UNREFERENCED_PARAMETER(Extension);
    return TRUE;
}

BOOLEAN
DiskResetBus(_In_ PVOID Extension, _In_ ULONG Path)
{
    /* No request is ever under way here: each is done when its call comes back. */
    UNREFERENCED_PARAMETER(Extension);
    UNREFERENCED_PARAMETER(Path);
    return TRUE;
}

VOID
DiskFree(_In_ PVOID Extension)
{
    UNREFERENCED_PARAMETER(Extension);
}

SCSI_ADAPTER_CONTROL_STATUS
DiskControl(_In_ PVOID Extension, _In_ SCSI_ADAPTER_CONTROL_TYPE Type, _In_ PVOID Parameters)
{
    UNREFERENCED_PARAMETER(Extension);

    if (Type == ScsiQuerySupportedControlTypes) {
        PSCSI_SUPPORTED_CONTROL_TYPE_LIST list = Parameters;
        ULONG index;

        for (index = 0; index < list->MaxControlType; index++) {
            list->SupportedTypeList[index] = index == ScsiQuerySupportedControlTypes ||
                                             index == ScsiStopAdapter || index == ScsiRestartAdapter;
        }
    }
    return ScsiAdapterControlSuccess;
}

/* Says why a request was not done, in the words of the protocol. */
static UCHAR
Refuse(_In_ PSTORAGE_REQUEST_BLOCK Srb, _In_ UCHAR Key, _In_ UCHAR Code)
{
    PSENSE_DATA sense = SrbGetSenseInfoBuffer(Srb);
    UCHAR length = SrbGetSenseInfoBufferLength(Srb);

    SrbSetScsiStatus(Srb, SCSISTAT_CHECK_CONDITION);
    if (sense == NULL || length < sizeof(*sense)) {
        return SRB_STATUS_ERROR;
    }
    RtlZeroMemory(sense, sizeof(*sense));
    sense->ErrorCode = SCSI_SENSE_ERRORCODE_FIXED_CURRENT;
    sense->Valid = 1;
    sense->SenseKey = Key;
    sense->AdditionalSenseLength = sizeof(*sense) - FIELD_OFFSET(SENSE_DATA, CommandSpecificInformation);
    sense->AdditionalSenseCode = Code;
    return SRB_STATUS_ERROR | SRB_STATUS_AUTOSENSE_VALID;
}

/* Gives back as much of an answer as was asked for. */
static UCHAR
Answer(_Inout_ PSTORAGE_REQUEST_BLOCK Srb, _In_reads_bytes_(Length) const VOID *Bytes, _In_ ULONG Length)
{
    PVOID into = SrbGetDataBuffer(Srb);
    ULONG room = SrbGetDataTransferLength(Srb);

    if (into == NULL || room == 0) {
        return SRB_STATUS_INVALID_REQUEST;
    }
    RtlZeroMemory(into, room);
    RtlCopyMemory(into, Bytes, min(room, Length));
    SrbSetDataTransferLength(Srb, min(room, Length));
    return SRB_STATUS_SUCCESS;
}

static UCHAR
Inquiry(_In_ const ABOUT *About, _Inout_ PSTORAGE_REQUEST_BLOCK Srb, _In_ const CDB *Cdb)
{
    static const UCHAR pages[] = {
        VPD_SUPPORTED_PAGES, VPD_SERIAL_NUMBER, VPD_DEVICE_IDENTIFIERS, VPD_BLOCK_LIMITS,
        VPD_BLOCK_DEVICE_CHARACTERISTICS};
    static const CHAR digits[] = "0123456789ABCDEF";
    UCHAR page[64];
    ULONG index;

    if (Cdb->CDB6INQUIRY3.EnableVitalProductData == 0) {
        INQUIRYDATA data;

        RtlZeroMemory(&data, sizeof(data));
        data.DeviceType = DIRECT_ACCESS_DEVICE;
        data.Versions = 6;
        data.ResponseDataFormat = 2;
        data.AdditionalLength = INQUIRYDATABUFFERSIZE - RTL_SIZEOF_THROUGH_FIELD(INQUIRYDATA, AdditionalLength);
        data.CommandQueue = 1;
        RtlCopyMemory(data.VendorId, "DSX     ", sizeof(data.VendorId));
        RtlCopyMemory(data.ProductId, "System disk     ", sizeof(data.ProductId));
        RtlCopyMemory(data.ProductRevisionLevel, "1   ", sizeof(data.ProductRevisionLevel));
        return Answer(Srb, &data, INQUIRYDATABUFFERSIZE);
    }

    /* Each page begins with the kind of the device, its own number, and how much is behind that. */
    RtlZeroMemory(page, sizeof(page));
    page[1] = Cdb->CDB6INQUIRY3.PageCode;
    switch (Cdb->CDB6INQUIRY3.PageCode) {
    case VPD_SUPPORTED_PAGES:
        page[3] = sizeof(pages);
        RtlCopyMemory(page + 4, pages, sizeof(pages));
        break;
    case VPD_SERIAL_NUMBER:
        page[3] = 2 * sizeof(About->Id);
        for (index = 0; index < sizeof(About->Id); index++) {
            page[4 + 2 * index] = digits[About->Id[index] >> 4];
            page[5 + 2 * index] = digits[About->Id[index] & 15];
        }
        break;
    case VPD_DEVICE_IDENTIFIERS:
        /* One, that a maker gives: his name and what he likes. */
        page[3] = 4 + 8 + sizeof(About->Id);
        page[4] = VpdCodeSetBinary;
        page[5] = VpdIdentifierTypeVendorId;
        page[7] = 8 + sizeof(About->Id);
        RtlCopyMemory(page + 8, "DSX     ", 8);
        RtlCopyMemory(page + 16, About->Id, sizeof(About->Id));
        break;
    case VPD_BLOCK_LIMITS:
        page[3] = 0x3C;
        *(ULONG UNALIGNED *)(page + 8) = RtlUlongByteSwap(LONGEST / BLOCK);
        break;
    case VPD_BLOCK_DEVICE_CHARACTERISTICS:
        /* It does not turn: nothing is won by reading in an order. */
        page[3] = 0x3C;
        page[5] = 1;
        break;
    default:
        return Refuse(Srb, SCSI_SENSE_ILLEGAL_REQUEST, SCSI_ADSENSE_INVALID_CDB);
    }
    return Answer(Srb, page, 4 + page[3]);
}

static UCHAR
Capacity(_In_ const ABOUT *About, _Inout_ PSTORAGE_REQUEST_BLOCK Srb, _In_ BOOLEAN IsLong)
{
    ULONG64 last = About->Length / BLOCK - 1;

    if (IsLong) {
        READ_CAPACITY16_DATA data;

        RtlZeroMemory(&data, sizeof(data));
        data.LogicalBlockAddress.QuadPart = (LONGLONG)RtlUlonglongByteSwap(last);
        data.BytesPerBlock = RtlUlongByteSwap(BLOCK);
        /* A page of memory is eight blocks here: 2 to the power of 3. */
        data.LogicalPerPhysicalExponent = 3;
        return Answer(Srb, &data, sizeof(data));
    } else {
        READ_CAPACITY_DATA data;

        data.LogicalBlockAddress = RtlUlongByteSwap((ULONG)min(last, MAXULONG));
        data.BytesPerBlock = RtlUlongByteSwap(BLOCK);
        return Answer(Srb, &data, sizeof(data));
    }
}

/* What the disk says of how it works. Nothing can be written to it yet, and it says so. */
static UCHAR
Mode(_Inout_ PSTORAGE_REQUEST_BLOCK Srb, _In_ const CDB *Cdb, _In_ BOOLEAN IsLong)
{
    UCHAR page = Cdb->MODE_SENSE.PageCode;
    UCHAR data[sizeof(MODE_PARAMETER_HEADER10) + sizeof(MODE_CACHING_PAGE)];
    ULONG head = IsLong ? sizeof(MODE_PARAMETER_HEADER10) : sizeof(MODE_PARAMETER_HEADER);
    ULONG length = head;

    RtlZeroMemory(data, sizeof(data));
    if (page == MODE_PAGE_CACHING || page == MODE_SENSE_RETURN_ALL) {
        PMODE_CACHING_PAGE caching = (PMODE_CACHING_PAGE)(data + head);

        caching->PageCode = MODE_PAGE_CACHING;
        caching->PageLength = sizeof(*caching) - 2;
        length += sizeof(*caching);
    }
    if (IsLong) {
        PMODE_PARAMETER_HEADER10 header = (PMODE_PARAMETER_HEADER10)data;

        header->ModeDataLength[1] = (UCHAR)(length - 2);
        header->DeviceSpecificParameter = MODE_DSP_WRITE_PROTECT;
    } else {
        PMODE_PARAMETER_HEADER header = (PMODE_PARAMETER_HEADER)data;

        header->ModeDataLength = (UCHAR)(length - 1);
        header->DeviceSpecificParameter = MODE_DSP_WRITE_PROTECT;
    }
    return Answer(Srb, data, length);
}

static UCHAR
Units(_Inout_ PSTORAGE_REQUEST_BLOCK Srb)
{
    /* How long the list is, and one unit whose number is 0. */
    static const UCHAR list[16] = {0, 0, 0, 8};

    return Answer(Srb, list, sizeof(list));
}

static UCHAR
Read(_In_ PVOID Extension, _In_ const ABOUT *About, _Inout_ PSTORAGE_REQUEST_BLOCK Srb, _In_ ULONG64 Block, _In_ ULONG Count)
{
    ULONG64 blocks = About->Length / BLOCK;
    PVOID into;

    if (Block > blocks || Count > blocks - Block) {
        return Refuse(Srb, SCSI_SENSE_ILLEGAL_REQUEST, SCSI_ADSENSE_ILLEGAL_BLOCK);
    }
    if (Count == 0) {
        return SRB_STATUS_SUCCESS;
    }
    if ((ULONG64)Count * BLOCK != SrbGetDataTransferLength(Srb)) {
        return SRB_STATUS_INVALID_REQUEST;
    }
    /* Whole pages, and one address for all of them. The process finds each page by the guest's own tables. */
    if (StorPortGetSystemAddress(Extension, (PSCSI_REQUEST_BLOCK)Srb, &into) != STOR_STATUS_SUCCESS) {
        return SRB_STATUS_INSUFFICIENT_RESOURCES;
    }
    if (DswAsk(ASK_READ, Block * BLOCK, (ULONG64)Count * BLOCK, into) != 0) {
        return Refuse(Srb, SCSI_SENSE_MEDIUM_ERROR, SCSI_ADSENSE_UNRECOVERED_ERROR);
    }
    return SRB_STATUS_SUCCESS;
}

static UCHAR
Command(_In_ PVOID Extension, _Inout_ PSTORAGE_REQUEST_BLOCK Srb)
{
    const ABOUT *about = Extension;
    const CDB *cdb = SrbGetCdb(Srb);

    if (SrbGetPathId(Srb) != 0 || SrbGetTargetId(Srb) != 0 || SrbGetLun(Srb) != 0) {
        return SRB_STATUS_NO_DEVICE;
    }
    if (cdb == NULL) {
        return SRB_STATUS_INVALID_REQUEST;
    }
    SrbSetScsiStatus(Srb, SCSISTAT_GOOD);
    switch (cdb->AsByte[0]) {
    case SCSIOP_TEST_UNIT_READY:
    case SCSIOP_START_STOP_UNIT:
    case SCSIOP_MEDIUM_REMOVAL:
    case SCSIOP_VERIFY:
    case SCSIOP_VERIFY16:
        return SRB_STATUS_SUCCESS;
    case SCSIOP_INQUIRY:
        return Inquiry(about, Srb, cdb);
    case SCSIOP_READ_CAPACITY:
        return Capacity(about, Srb, FALSE);
    case SCSIOP_SERVICE_ACTION_IN16:
        if (cdb->READ_CAPACITY16.ServiceAction == SERVICE_ACTION_READ_CAPACITY16) {
            return Capacity(about, Srb, TRUE);
        }
        break;
    case SCSIOP_REPORT_LUNS:
        return Units(Srb);
    case SCSIOP_MODE_SENSE:
        return Mode(Srb, cdb, FALSE);
    case SCSIOP_MODE_SENSE10:
        return Mode(Srb, cdb, TRUE);
    case SCSIOP_READ:
        return Read(
            Extension, about, Srb, RtlUlongByteSwap(*(const ULONG UNALIGNED *)(cdb->AsByte + 2)),
            RtlUshortByteSwap(*(const USHORT UNALIGNED *)(cdb->AsByte + 7)));
    case SCSIOP_READ16:
        return Read(
            Extension, about, Srb, RtlUlonglongByteSwap(*(const ULONG64 UNALIGNED *)(cdb->AsByte + 2)),
            RtlUlongByteSwap(*(const ULONG UNALIGNED *)(cdb->AsByte + 10)));
    case SCSIOP_WRITE:
    case SCSIOP_WRITE16:
        return Refuse(Srb, SCSI_SENSE_DATA_PROTECT, SCSI_ADSENSE_WRITE_PROTECT);
    default:
        break;
    }
    return Refuse(Srb, SCSI_SENSE_ILLEGAL_REQUEST, SCSI_ADSENSE_ILLEGAL_COMMAND);
}

BOOLEAN
DiskStartIo(_In_ PVOID Extension, _In_ PSCSI_REQUEST_BLOCK Request)
{
    PSTORAGE_REQUEST_BLOCK srb = (PSTORAGE_REQUEST_BLOCK)Request;
    UCHAR status;

    switch (SrbGetSrbFunction(srb)) {
    case SRB_FUNCTION_EXECUTE_SCSI:
        status = Command(Extension, srb);
        break;
    case SRB_FUNCTION_FLUSH:
    case SRB_FUNCTION_SHUTDOWN:
    case SRB_FUNCTION_RESET_BUS:
    case SRB_FUNCTION_RESET_DEVICE:
    case SRB_FUNCTION_RESET_LOGICAL_UNIT:
    case SRB_FUNCTION_PNP:
    case SRB_FUNCTION_POWER:
        status = SRB_STATUS_SUCCESS;
        break;
    default:
        status = SRB_STATUS_INVALID_REQUEST;
        break;
    }
    SrbSetSrbStatus(srb, status);
    StorPortNotification(RequestComplete, Extension, Request);
    return TRUE;
}

NTSTATUS
DriverEntry(_In_ PDRIVER_OBJECT Driver, _In_ PUNICODE_STRING Settings)
{
    VIRTUAL_HW_INITIALIZATION_DATA data;

    RtlZeroMemory(&data, sizeof(data));
    data.HwInitializationDataSize = sizeof(data);
    data.AdapterInterfaceType = Internal;
    data.HwInitialize = DiskInitialize;
    data.HwStartIo = DiskStartIo;
    data.HwFindAdapter = DiskFind;
    data.HwResetBus = DiskResetBus;
    data.HwAdapterControl = DiskControl;
    data.HwFreeAdapterResources = DiskFree;
    data.DeviceExtensionSize = sizeof(ABOUT);
    data.MapBuffers = STOR_MAP_NON_READ_WRITE_BUFFERS;
    data.TaggedQueuing = TRUE;
    data.AutoRequestSense = TRUE;
    data.MultipleRequestPerLu = TRUE;
    return StorPortInitialize(Driver, Settings, (PHW_INITIALIZATION_DATA)&data, NULL);
}
