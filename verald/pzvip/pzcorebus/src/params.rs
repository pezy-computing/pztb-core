//========================================
//
// Copyright (c) 2026 PEZY Computing, K.K.
//
//========================================

//! The bus's parameters ([`PzCoreBusParams`], `pzcorebus_pkg::bus_params`):
//! their values as a profile takes them, the widths and sizes derived from
//! them, and their check.

use crate::config::PzCoreBusConfigError;
use crate::{PzCoreBusParams, PzCoreBusProfile, pzcorebus_pkg};

impl PzCoreBusParams {
    /// The parameters as pzbcm's `create_config` takes them: on a bus
    /// other than MEMORY_H, the unit data width and the largest data width
    /// are the data width, and no response boundary; a CSR bus has a length
    /// of 1 and no atomic command or message code.
    pub fn normalized(&self) -> Self {
        let mut params = *self;
        if !self.is_memory_h() {
            params.unit_data_width = self.data_width;
            params.max_data_width = self.data_width;
            params.response_boundary = 0;
        }
        if self.is_csr() {
            params.max_length = 1;
            params.atomic_command_width = 0;
            params.message_code_width = 0;
        }
        params
    }

    pub fn is_csr(&self) -> bool {
        self.profile == PzCoreBusProfile::Csr
    }

    /// Whether the bus is a memory bus: MEMORY_L or MEMORY_H.
    pub fn is_memory(&self) -> bool {
        !self.is_csr()
    }

    pub fn is_memory_h(&self) -> bool {
        self.profile == PzCoreBusProfile::MemoryH
    }

    /// The width of `mlength`: none on a CSR bus, 1 for a largest length
    /// of 1.
    pub fn length_width(&self) -> u32 {
        if self.is_csr() {
            0
        } else if self.max_length >= 2 {
            self.max_length.ilog2()
        } else {
            1
        }
    }

    /// The width of `mparam`: the wider of the atomic command's and the
    /// message code's.
    pub fn request_param_width(&self) -> u32 {
        self.atomic_command_width.max(self.message_code_width)
    }

    /// The width of `mdata_byteen`; 0 without the byte enable.
    pub fn byte_enable_width(&self) -> u32 {
        if self.use_byte_enable {
            self.data_width / 8
        } else {
            0
        }
    }

    /// The width of `sresp_uniten`; 0 on a bus other than MEMORY_H.
    pub fn unit_enable_width(&self) -> u32 {
        if self.is_memory_h() {
            self.max_data_width / self.unit_data_width
        } else {
            0
        }
    }

    /// The width of `sresp_last`: 2 on MEMORY_H, 1 on MEMORY_L, none on
    /// CSR.
    pub fn response_last_width(&self) -> u32 {
        match self.profile {
            PzCoreBusProfile::Csr => 0,
            PzCoreBusProfile::MemoryL => 1,
            _ => 2,
        }
    }

    /// The units of a request's beat.
    pub fn data_size(&self) -> u32 {
        self.data_width / self.unit_data_width
    }

    /// The units of a MEMORY_H response's beat at most.
    pub fn max_data_size(&self) -> u32 {
        self.max_data_width / self.unit_data_width
    }

    /// A request's beats at most: the largest length's beats, a request's
    /// units counted from its first beat's start being the largest length
    /// at most.
    pub fn max_burst_length(&self) -> u32 {
        (self.max_length / self.data_size()).max(1)
    }

    /// An atomic's largest length: a beat's units, the largest length at
    /// most (its payload is one beat, from the beat's first unit).
    pub fn max_atomic_length(&self) -> u32 {
        self.max_length.min(self.data_size())
    }

    /// The bits of an address below a unit's (log2 of a unit's bytes).
    pub fn address_shift(&self) -> u32 {
        (self.unit_data_width / 8).trailing_zeros()
    }

    /// Checks the parameters, as pzvip_corebus's constraints and pzbcm's
    /// configuration: the widths within the project's properties, and each
    /// profile's limits.
    pub fn validate(&self) -> Result<(), PzCoreBusConfigError> {
        use pzcorebus_pkg::{
            ADDRESS_WIDTH, ATOMIC_COMMAND_WIDTH, ID_WIDTH, MAX_DATA_WIDTH, MAX_LENGTH,
            MESSAGE_CODE_WIDTH, MIN_DATA_WIDTH, REQUEST_INFO_WIDTH, RESPONSE_INFO_WIDTH,
        };
        let fail = |what: String| Err(PzCoreBusConfigError(what));
        let at_most = |name: &str, value: u32, limit: u32| {
            if value > limit {
                fail(format!("{name} {value} is above the interface's {limit}"))
            } else {
                Ok(())
            }
        };
        at_most("id_width", self.id_width, ID_WIDTH)?;
        if !(1..=ADDRESS_WIDTH).contains(&self.address_width) {
            return fail(format!(
                "address_width {} is not within 1..={ADDRESS_WIDTH}",
                self.address_width
            ));
        }
        if !(1..=MAX_LENGTH).contains(&self.max_length) || !self.max_length.is_power_of_two() {
            return fail(format!(
                "max_length {} is not a power of two within 1..={MAX_LENGTH}",
                self.max_length
            ));
        }
        at_most(
            "atomic_command_width",
            self.atomic_command_width,
            ATOMIC_COMMAND_WIDTH,
        )?;
        at_most(
            "message_code_width",
            self.message_code_width,
            MESSAGE_CODE_WIDTH,
        )?;
        at_most(
            "request_info_width",
            self.request_info_width,
            REQUEST_INFO_WIDTH,
        )?;
        at_most(
            "response_info_width",
            self.response_info_width,
            RESPONSE_INFO_WIDTH,
        )?;
        let unit = self.unit_data_width;
        if !(MIN_DATA_WIDTH..=MAX_DATA_WIDTH).contains(&unit) || !unit.is_power_of_two() {
            return fail(format!(
                "unit_data_width {unit} is not a power of two within \
                 {MIN_DATA_WIDTH}..={MAX_DATA_WIDTH}"
            ));
        }
        if !(unit..=MAX_DATA_WIDTH).contains(&self.max_data_width)
            || !self.max_data_width.is_multiple_of(unit)
        {
            return fail(format!(
                "max_data_width {} is not a multiple of unit_data_width {unit} within \
                 {unit}..={MAX_DATA_WIDTH}",
                self.max_data_width
            ));
        }
        if !(unit..=self.max_data_width).contains(&self.data_width)
            || !self.data_width.is_multiple_of(unit)
        {
            return fail(format!(
                "data_width {} is not a multiple of unit_data_width {unit} within \
                 {unit}..={}",
                self.data_width, self.max_data_width
            ));
        }
        if self.is_memory_h() {
            let bytes = self.max_data_width / 8;
            if self.response_boundary < bytes || !self.response_boundary.is_multiple_of(bytes) {
                return fail(format!(
                    "MEMORY_H's response_boundary {} is not a multiple of max_data_width's \
                     bytes ({bytes})",
                    self.response_boundary
                ));
            }
        } else if unit != self.data_width || self.max_data_width != self.data_width {
            return fail(format!(
                "{:?}'s unit_data_width ({unit}) and max_data_width ({}) are its \
                 data_width ({})",
                self.profile, self.max_data_width, self.data_width
            ));
        }
        if self.is_csr() {
            if self.max_length != 1 {
                return fail(format!("CSR's max_length is 1, not {}", self.max_length));
            }
            if self.atomic_command_width != 0 || self.message_code_width != 0 {
                return fail(
                    "CSR has no atomic command or message code: their widths are 0".into(),
                );
            }
        }
        Ok(())
    }
}
